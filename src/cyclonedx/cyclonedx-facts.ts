import { engine } from '../engine/engine.js'
import { engineError } from '../graph/graph-errors.js'
import { canonicalJson, compareCodeUnits, isJsonObject } from '../util/canonical-json.js'
import { CycloneDXError, cycloneDXJson } from './cyclonedx-bom.js'
import { CYCLONEDX_COMPONENT_MEMBERS } from './cyclonedx-overlays.js'

import type { MicroSBOMCheckOptions, MicroSBOMDocument } from '../facts/document.js'
import type { NativeCycloneDXBom } from '../query/graph-query-native.js'
import type { JsonValue } from '../util/canonical-json.js'
import type { CycloneDXComponent, CycloneDXEntries, CycloneDXJsonObject, CycloneDXRule } from './cyclonedx-bom.js'
import type { CycloneDXComponentMember, CycloneDXComponentType, CycloneDXOverlayValues } from './cyclonedx-overlays.js'

export const CYCLONEDX_EXPORT_VERSION = '1.6'

type FieldMember = Exclude<CycloneDXComponentMember, 'evidence'>

/** A component's members the host states; the exporter writes `evidence`. */
export type CycloneDXComponentFields = {
  readonly type: CycloneDXComponentType
  readonly name: string
} & {
  readonly [Member in Exclude<FieldMember, 'type' | 'name'>]?: CycloneDXOverlayValues[`cyclonedx.${Member}`]
}

/** The first claim of each `cyclonedx.<member>` the graph states of a package, but `evidence`. */
export type CycloneDXStatedFields = {
  readonly [Member in FieldMember]?: CycloneDXOverlayValues[`cyclonedx.${Member}`]
}

type CycloneDXStated = CycloneDXStatedFields & { readonly evidence?: CycloneDXOverlayValues['cyclonedx.evidence'] }

/** The BOM's workspace: workspace `workspace` of graph `graph`. */
export type FactCycloneDXWorkspace = { readonly graph: number; readonly workspace: number }

/** The host's members of each component; a member it gives overrides the graph's `stated` one. */
export type FactCycloneDXComponentsOf = {
  readonly package: (
    pkg: FactCycloneDXWorkspace & { readonly id: string; readonly stated: CycloneDXStatedFields },
  ) => CycloneDXComponentFields
  // A member that is no package, by its key.
  readonly member: (member: FactCycloneDXWorkspace & { readonly key: string }) => CycloneDXComponentFields
}

export type FactCycloneDXOptions = MicroSBOMCheckOptions & FactCycloneDXComponentsOf

const FIELD_MEMBERS = CYCLONEDX_COMPONENT_MEMBERS.filter((member): member is FieldMember => member !== 'evidence')

const RULES: ReadonlySet<string> = new Set<CycloneDXRule>(['invalidRef', 'duplicateBomRef', 'readBom'])

function isRule(rule: string): rule is CycloneDXRule {
  return RULES.has(rule)
}

/** The CycloneDX 1.6 BOM of each workspace of graph `graph` of `document` (§8 Export). */
export async function factCycloneDX(
  document: MicroSBOMDocument,
  graph: number,
  options: FactCycloneDXOptions,
): Promise<CycloneDXJsonObject[]> {
  if (!Number.isInteger(graph) || graph < 0 || graph >= document.graphs) {
    throw new RangeError(`No graph ${graph} of the document's ${document.graphs}`)
  }
  const { budget, timeLimitMs, memoryLimit } = options
  const written = (value: number | undefined) => (value === undefined || Number.isFinite(value) ? value : String(value))
  let boms: NativeCycloneDXBom[]
  try {
    boms = await engine().factCycloneDX(
      document.native,
      graph,
      JSON.stringify({ budget: written(budget), timeLimitMs: written(timeLimitMs), memoryLimit: written(memoryLimit) }),
    )
  } catch (error) {
    throw engineError(error, (rule, message) => (isRule(rule) ? new CycloneDXError(rule, message) : new Error(message)))
  }
  return boms.map((bom) => bomJson(bom, options))
}

function bomJson(bom: NativeCycloneDXBom, componentsOf: FactCycloneDXComponentsOf): CycloneDXJsonObject {
  const at = { graph: bom.graph, workspace: bom.workspace }
  const components: CycloneDXComponent[] = []
  const dependencies = new Map<string, CycloneDXEntries>()
  for (const { bomRef, package: isPackage, dependsOn, files, stated: text } of bom.components) {
    const { evidence, ...stated }: CycloneDXStated = JSON.parse(text)
    const fields = isPackage ? componentsOf.package({ ...at, id: bomRef, stated }) : componentsOf.member({ ...at, key: bomRef })
    components.push({ bomRef, members: cycloneDXComponentMembers(fields, files, { stated, evidence }), parent: undefined })
    if (dependsOn) {
      dependencies.set(bomRef, { dependsOn })
    }
  }
  const tools = bom.tools.map(({ name, version }) => ({ type: 'application', name, ...(version === undefined || version === null ? {} : { version }) }))
  return cycloneDXJson({
    rest: {
      $schema: `http://cyclonedx.org/schema/bom-${CYCLONEDX_EXPORT_VERSION}.schema.json`,
      bomFormat: 'CycloneDX',
      specVersion: CYCLONEDX_EXPORT_VERSION,
      ...(tools.length ? { metadata: { tools: { components: tools } } } : {}),
      ...(bom.compositions.length ? { compositions: bom.compositions } : {}),
    },
    root: bom.root ?? undefined,
    components,
    dependencies,
  })
}

/**
 * A component's members: the host's `fields`, else the `stated` ones, and
 * `files` as `evidence.occurrences` after the stated `evidence`'s own.
 */
export function cycloneDXComponentMembers(
  fields: CycloneDXComponentFields,
  files: Iterable<string>,
  { stated = {}, evidence }: { readonly stated?: CycloneDXStatedFields; readonly evidence?: JsonValue | undefined } = {},
): Map<CycloneDXComponentMember, JsonValue> {
  const members = new Map<CycloneDXComponentMember, JsonValue>()
  for (const member of FIELD_MEMBERS) {
    const value = fields[member] ?? stated[member]
    if (value !== undefined) {
      members.set(member, value)
    }
  }
  const found = [...files].sort(compareCodeUnits).map((location) => ({ location }))
  if (evidence === undefined || !found.length) {
    const written = evidence ?? (found.length ? { occurrences: found } : undefined)
    if (written !== undefined) {
      members.set('evidence', written)
    }
    return members
  }
  const listed = isJsonObject(evidence) ? (evidence['occurrences'] ?? []) : undefined
  if (!isJsonObject(evidence) || !Array.isArray(listed)) {
    throw new CycloneDXError('unwritable', 'A component states evidence its files cannot be added to')
  }
  const seen = new Set(listed.map((occurrence) => canonicalJson(occurrence)))
  members.set('evidence', { ...evidence, occurrences: [...listed, ...found.filter((occurrence) => !seen.has(canonicalJson(occurrence)))] })
  return members
}
