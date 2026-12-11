import { projectSBOM, projectSBOMs } from '../projection/sbom-projection.js'
import { compareCodeUnits } from '../util/canonical-json.js'
import { CYCLONEDX_BOM_LINK, CycloneDXError, cycloneDXJson } from './cyclonedx-bom.js'
import { CYCLONEDX_COMPONENT_MEMBERS } from './cyclonedx-overlays.js'
import { writeCycloneDX } from './cyclonedx-write.js'

import type { MicroSBOMLoadOptions, MicroSBOMOverlays } from '../overlay/overlay.js'
import type { MicroSBOMOverlayValues } from '../overlay/overlay-registry.js'
import type { SBOMCompleteness, SBOMProjection } from '../projection/sbom-projection.js'
import type { JsonValue } from '../util/canonical-json.js'
import type { CycloneDXComponent, CycloneDXDependency, CycloneDXJsonObject } from './cyclonedx-bom.js'
import type {
  CycloneDXComponentMember,
  CycloneDXComponentType,
  CycloneDXOverlayValues,
} from './cyclonedx-overlays.js'

export const CYCLONEDX_EXPORT_VERSION = '1.6'

const COMPOSITION_ORDER: readonly SBOMCompleteness[] = ['complete', 'unknown', 'incomplete']

type FieldMember = Exclude<CycloneDXComponentMember, 'evidence'>

/** A component's members the host states; the exporter writes `evidence`. */
export type CycloneDXComponentFields = {
  readonly type: CycloneDXComponentType
  readonly name: string
} & {
  readonly [Member in Exclude<FieldMember, 'type' | 'name'>]?: CycloneDXOverlayValues[`cyclonedx.${Member}`]
}

// Nodes; the BOM is the workspace subject `[producer, workspace]`.
export type CycloneDXExported = { readonly node: number; readonly producer: number; readonly workspace: number }

export type CycloneDXComponentsOf = {
  readonly package: (pkg: CycloneDXExported & { readonly id: string }) => CycloneDXComponentFields
  // A member that is no package.
  readonly member: (member: CycloneDXExported & { readonly key: string }) => CycloneDXComponentFields
}

export type CycloneDXExportOptions = MicroSBOMLoadOptions & CycloneDXComponentsOf

const FIELD_MEMBERS = CYCLONEDX_COMPONENT_MEMBERS.filter(
  (member): member is FieldMember => member !== 'evidence',
)

/**
 * One BOM per workspace of `producer`: the BOM `addCycloneDX` read, or the
 * projection of each workspace (§7).
 */
export async function exportCycloneDX<
  P,
  Values extends MicroSBOMOverlayValues & CycloneDXOverlayValues,
>(
  overlays: MicroSBOMOverlays<P, Values>,
  producer: number,
  options: CycloneDXExportOptions,
): Promise<CycloneDXJsonObject[]> {
  if (overlays.get('cyclonedx.bom', [producer]) !== undefined) {
    return [await writeCycloneDX(overlays, producer)]
  }
  const projections = await projectSBOMs(overlays, producer, options)
  return projections.map(projection => cycloneDXOf(overlays, projection, options))
}

/** The CycloneDX BOM of the workspace subject `[producer, workspace]` (§7). */
export async function projectCycloneDX<P, Values extends MicroSBOMOverlayValues>(
  overlays: MicroSBOMOverlays<P, Values>,
  producer: number,
  workspace: number,
  options: CycloneDXExportOptions,
): Promise<CycloneDXJsonObject> {
  return cycloneDXOf(overlays, await projectSBOM(overlays, producer, workspace, options), options)
}

function cycloneDXOf<P, Values extends MicroSBOMOverlayValues>(
  overlays: MicroSBOMOverlays<P, Values>,
  { producer, workspace, records }: SBOMProjection,
  options: CycloneDXComponentsOf,
): CycloneDXJsonObject {
  const { store } = overlays
  const refs = new Map<number, string>()
  const named = new Set<string>()
  for (const { node } of records) {
    const stored = store.readStored(node)
    const ref = stored.kind === 'package' ? stored.id : stored.kind === 'member' ? stored.key : undefined
    if (ref === undefined) {
      throw new Error(`Node ${node} is neither a package nor a member`)
    }
    if (ref.length === 0 || ref.startsWith(CYCLONEDX_BOM_LINK)) {
      throw new CycloneDXError('invalidRef', `${JSON.stringify(ref)} cannot be a bom-ref`)
    }
    if (named.has(ref)) {
      throw new CycloneDXError('duplicateBomRef', `Two components would have bom-ref ${ref}`)
    }
    named.add(ref)
    refs.set(node, ref)
  }
  const refOf = (node: number) => {
    const ref = refs.get(node)
    if (ref === undefined) {
      throw new Error(`No record ${node}`)
    }
    return ref
  }

  const components: CycloneDXComponent[] = []
  const dependencies = new Map<string, CycloneDXDependency>()
  const stated: Record<SBOMCompleteness, string[]> = { complete: [], unknown: [], incomplete: [] }
  for (const { node, dependsOn, completeness, files } of records) {
    const ref = refOf(node)
    const fields =
      store.kindOf(node) === 'package'
        ? options.package({ id: ref, node, producer, workspace })
        : options.member({ key: ref, node, producer, workspace })
    components.push({ bomRef: ref, members: membersOf(fields, files), parent: undefined })
    if (dependsOn) {
      dependencies.set(ref, { dependsOn: Array.from(dependsOn, refOf), provides: undefined })
    }
    stated[completeness].push(ref)
  }
  const [root] = components
  if (!root) {
    throw new Error(`Workspace ${workspace} has no root`)
  }
  const compositions = COMPOSITION_ORDER.filter(aggregate => stated[aggregate].length).map(aggregate => ({
    aggregate,
    dependencies: stated[aggregate].sort(compareCodeUnits),
  }))
  const generatedBy = overlays.get('producer', [producer])
  return cycloneDXJson({
    rest: {
      $schema: `http://cyclonedx.org/schema/bom-${CYCLONEDX_EXPORT_VERSION}.schema.json`,
      bomFormat: 'CycloneDX',
      specVersion: CYCLONEDX_EXPORT_VERSION,
      metadata: generatedBy
        ? {
            tools: {
              components: [
                {
                  type: 'application',
                  name: generatedBy.name,
                  ...(generatedBy.version === undefined ? {} : { version: generatedBy.version }),
                },
              ],
            },
          }
        : {},
      ...(compositions.length ? { compositions } : {}),
    },
    root: root.bomRef,
    components,
    dependencies,
  })
}

function membersOf(
  fields: CycloneDXComponentFields,
  files: ReadonlySet<string>,
): Map<CycloneDXComponentMember, JsonValue> {
  const members = new Map<CycloneDXComponentMember, JsonValue>()
  for (const member of FIELD_MEMBERS) {
    const value = fields[member]
    if (value !== undefined) {
      members.set(member, value)
    }
  }
  if (files.size) {
    members.set('evidence', {
      occurrences: [...files].sort(compareCodeUnits).map(location => ({ location })),
    })
  }
  return members
}
