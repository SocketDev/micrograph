import { projectSBOM, projectSBOMs } from '../projection/sbom-projection.js'
import { compareCodeUnits } from '../util/canonical-json.js'
import {
  SPDXError,
  SPDX_DOCUMENT_ID,
  SPDX_ID_PATTERN,
  SPDX_PACKAGE_MEMBERS,
  SPDX_NOASSERTION,
  SPDX_NONE,
  SPDX_VERSION,
  spdxJson,
} from './spdx-document.js'
import { writeSPDX } from './spdx-write.js'

import type { MicroSBOMLoadOptions, MicroSBOMOverlays } from '../overlay/overlay.js'
import type { MicroSBOMOverlayValues } from '../overlay/overlay-registry.js'
import type { SBOMProjection } from '../projection/sbom-projection.js'
import type { JsonValue } from '../util/canonical-json.js'
import type { SPDXDependencies, SPDXJsonObject, SPDXPackage, SPDXPackageMember } from './spdx-document.js'
import type { SPDXOverlayValues } from './spdx-overlays.js'

export const SPDX_DATA_LICENSE = 'CC0-1.0'

// The document is the workspace subject `[producer, workspace]`.
export type SPDXExported = { readonly producer: number; readonly workspace: number }

export type SPDXDocumentFields = {
  readonly name: string
  readonly documentNamespace: string
  readonly creationInfo: {
    readonly created: string
    readonly creators: readonly [string, ...string[]]
    readonly comment?: string
    readonly licenseListVersion?: string
  }
  readonly comment?: string
}

// The export holds no files, so `filesAnalyzed` is false and what 7.8, 7.9 and 7.14 tie to files is absent.
const FILE_MEMBERS = ['filesAnalyzed', 'hasFiles', 'packageVerificationCode', 'licenseInfoFromFiles'] as const
type FileMember = (typeof FILE_MEMBERS)[number]
type FieldMember = Exclude<SPDXPackageMember, FileMember>

/** A package's members the host states; `downloadLocation` defaults to `NOASSERTION`. */
export type SPDXPackageFields = {
  readonly SPDXID: string
  readonly name: string
} & { readonly [Member in Exclude<FieldMember, 'SPDXID' | 'name'>]?: JsonValue }

export type SPDXElementsOf = {
  readonly document: (document: SPDXExported) => SPDXDocumentFields
  readonly package: (pkg: SPDXExported & { readonly id: string; readonly node: number }) => SPDXPackageFields
  // A member that is no package.
  readonly member: (member: SPDXExported & { readonly key: string; readonly node: number }) => SPDXPackageFields
}

export type SPDXExportOptions = MicroSBOMLoadOptions & SPDXElementsOf

const URI_SCHEME = /^[A-Za-z][A-Za-z0-9+.-]*:/
const NOT_FIELDS: ReadonlySet<SPDXPackageMember> = new Set<SPDXPackageMember>(['SPDXID', ...FILE_MEMBERS])
const FIELD_MEMBERS = SPDX_PACKAGE_MEMBERS.filter(
  (member): member is Exclude<FieldMember, 'SPDXID'> => !NOT_FIELDS.has(member),
)

/**
 * One document per workspace of `producer`: the document `addSPDX` read, or
 * the projection of each workspace (§7).
 */
export async function exportSPDX<P, Values extends MicroSBOMOverlayValues & SPDXOverlayValues>(
  overlays: MicroSBOMOverlays<P, Values>,
  producer: number,
  options: SPDXExportOptions,
): Promise<SPDXJsonObject[]> {
  if (overlays.get('spdx.document', [producer]) !== undefined) {
    return [await writeSPDX(overlays, producer)]
  }
  const projections = await projectSBOMs(overlays, producer, options)
  return projections.map(projection => spdxOf(overlays, projection, options))
}

/** The SPDX document of the workspace subject `[producer, workspace]` (§7). */
export async function projectSPDX<P, Values extends MicroSBOMOverlayValues>(
  overlays: MicroSBOMOverlays<P, Values>,
  producer: number,
  workspace: number,
  options: SPDXExportOptions,
): Promise<SPDXJsonObject> {
  return spdxOf(overlays, await projectSBOM(overlays, producer, workspace, options), options)
}

function relationship(from: string, to: string): SPDXJsonObject {
  return { spdxElementId: from, relationshipType: 'DEPENDS_ON', relatedSpdxElement: to }
}

function spdxOf<P, Values extends MicroSBOMOverlayValues>(
  overlays: MicroSBOMOverlays<P, Values>,
  { producer, workspace, records }: SBOMProjection,
  options: SPDXElementsOf,
): SPDXJsonObject {
  const { store } = overlays
  const { name, documentNamespace, creationInfo, comment } = options.document({ producer, workspace })
  if (!URI_SCHEME.test(documentNamespace) || documentNamespace.includes('#')) {
    throw new SPDXError('malformed', `${JSON.stringify(documentNamespace)} is no namespace: 6.5 wants a scheme and no "#"`)
  }
  const ids = new Map<number, string>()
  const named = new Set<string>([SPDX_DOCUMENT_ID])
  const packages: SPDXPackage[] = []
  for (const { node } of records) {
    const kind = store.kindOf(node)
    const ref = store.identity(node, kind === 'package' ? 'id' : 'key')
    if (ref === undefined || (kind !== 'package' && kind !== 'member')) {
      throw new Error(`Node ${node} is neither a package nor a member`)
    }
    const fields =
      kind === 'package'
        ? options.package({ id: ref, node, producer, workspace })
        : options.member({ key: ref, node, producer, workspace })
    const spdxId = fields.SPDXID
    if (!SPDX_ID_PATTERN.test(spdxId)) {
      throw new SPDXError('malformed', `${JSON.stringify(spdxId)} is not an SPDXID (7.2)`)
    }
    if (named.has(spdxId)) {
      throw new SPDXError('duplicateSpdxId', `Two packages would have SPDXID ${spdxId}`)
    }
    named.add(spdxId)
    ids.set(node, spdxId)
    const members: { [member: string]: JsonValue } = { downloadLocation: SPDX_NOASSERTION, filesAnalyzed: false }
    for (const member of FIELD_MEMBERS) {
      const value = fields[member]
      if (value !== undefined) {
        members[member] = value
      }
    }
    packages.push({ spdxId, members })
  }
  const idOf = (node: number) => {
    const id = ids.get(node)
    if (id === undefined) {
      throw new Error(`No record ${node}`)
    }
    return id
  }

  const dependencies = new Map<string, SPDXDependencies>()
  for (const { node, dependsOn, completeness } of records) {
    const spdxId = idOf(node)
    const targets = Array.from(dependsOn ?? [], idOf).sort(compareCodeUnits)
    const statements = targets.map(target => relationship(spdxId, target))
    const unknown = completeness !== 'complete'
    if (unknown) {
      statements.push(relationship(spdxId, SPDX_NOASSERTION))
    } else if (dependsOn?.size === 0) {
      statements.push(relationship(spdxId, SPDX_NONE))
    }
    dependencies.set(spdxId, { statements, dependsOn: targets, unresolved: unknown })
  }
  const [root] = packages
  if (!root) {
    throw new Error(`Workspace ${workspace} has no root`)
  }
  const generatedBy = overlays.get('producer', [producer])
  const tool = generatedBy?.version === undefined ? undefined : `Tool: ${generatedBy.name}-${generatedBy.version}`
  const creators =
    tool === undefined || creationInfo.creators.includes(tool) ? creationInfo.creators : [...creationInfo.creators, tool]
  return spdxJson({
    rest: {
      spdxVersion: SPDX_VERSION,
      dataLicense: SPDX_DATA_LICENSE,
      SPDXID: SPDX_DOCUMENT_ID,
      name,
      documentNamespace,
      creationInfo: { ...creationInfo, creators },
      ...(comment === undefined ? {} : { comment }),
    },
    namespace: documentNamespace,
    root: root.spdxId,
    packages,
    dependencies,
    relationships: [{ spdxElementId: SPDX_DOCUMENT_ID, relationshipType: 'DESCRIBES', relatedSpdxElement: root.spdxId }],
  })
}
