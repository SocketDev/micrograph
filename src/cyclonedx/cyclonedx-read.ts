import { addSingleMemberProducer } from '../lockfile/lockfile.js'
import { canonicalJson, compareCodeUnits, inCanonicalOrder } from '../util/canonical-json.js'
import { cycloneDXCompleteness, cycloneDXServices, parseCycloneDX } from './cyclonedx-bom.js'
import { cycloneDXRun } from './cyclonedx-equivalence.js'
import { cycloneDXComponentOverlay } from './cyclonedx-overlays.js'

import type { SingleMemberDependencies, SingleMemberDocumentRoot } from '../lockfile/lockfile.js'
import type { FactsSBOMOverlays } from '../overlay/overlay.js'
import type { SBOMCompleteness } from '../projection/sbom-projection.js'
import type { CycloneDXBom, CycloneDXDependency, CycloneDXEntries } from './cyclonedx-bom.js'
import type { CycloneDXOverlayValues } from './cyclonedx-overlays.js'

export const CYCLONEDX_TOOL = 'cyclonedx'
export const CYCLONEDX_GROUP = 'dependencies'
// A bom-ref is never empty, so no component's is the key of the BOM's own member; the BOM is no component the graph represents.
export const CYCLONEDX_BOM_ROOT: SingleMemberDocumentRoot = { key: '', readings: [{ dependsOn: [], unresolved: true }] }

export type CycloneDXReadOptions = {
  // The BOM's path, relative to whatever the host reads it from.
  readonly source?: string
}

/**
 * Adds a CycloneDX JSON BOM to `overlays` as one producer, and returns the
 * producer's node.
 */
export async function addCycloneDX<Values extends CycloneDXOverlayValues>(
  overlays: FactsSBOMOverlays<string, Values>,
  json: unknown,
  options: CycloneDXReadOptions = {},
): Promise<number> {
  const bom = parseCycloneDX(json)
  return read(overlays, bom, cycloneDXRun(json), options)
}

/** The purl a component states, given its package's `id`, its bom-ref. */
export function cycloneDXPurl<P, Values extends CycloneDXOverlayValues>(
  overlays: FactsSBOMOverlays<P, Values>,
  path: readonly number[],
  bomRef: string,
): string | undefined {
  const purl: string | undefined = overlays.get('cyclonedx.purl', path)
  return overlays.get('cyclonedx.purlIsRef', path) === true ? bomRef : purl
}

const FLAGS: Readonly<Record<SBOMCompleteness, Omit<SingleMemberDependencies, 'dependsOn'>>> = {
  complete: {},
  unknown: { unresolved: true },
  incomplete: { unresolved: true, incomplete: true },
}

// A component entry's targets but services, which are no packages.
function componentsOf(dependsOn: readonly string[], services: ReadonlySet<string>): readonly string[] {
  return services.size && dependsOn.some(ref => services.has(ref)) ? dependsOn.filter(ref => !services.has(ref)) : dependsOn
}

function unionOf(entries: readonly CycloneDXDependency[], services: ReadonlySet<string>): readonly string[] {
  const union = new Set<string>()
  for (const { dependsOn } of entries) {
    for (const ref of dependsOn) {
      if (!services.has(ref)) {
        union.add(ref)
      }
    }
  }
  return [...union]
}

/**
 * A component's readings: every component its entries list, as each
 * composition stating them reads them, or as the entries alone do where none does.
 */
export function cycloneDXReadings(
  entries: CycloneDXEntries | undefined,
  stated: readonly SBOMCompleteness[] | undefined,
  services: ReadonlySet<string>,
): SingleMemberDependencies[] {
  const listed = entries !== undefined && ('dependsOn' in entries || entries.length > 0)
  const dependsOn = !listed ? [] : 'dependsOn' in entries ? componentsOf(entries.dependsOn, services) : unionOf(entries, services)
  if (!stated?.length) {
    return [listed ? { dependsOn } : { dependsOn, unresolved: true }]
  }
  return stated.map(completeness => ({ dependsOn, ...FLAGS[completeness] }))
}

/** The entries a component's readings state where `cyclonedx.dependencies` gives none. */
export function cycloneDXEntries(
  readings: readonly SingleMemberDependencies[],
  stated: readonly SBOMCompleteness[] | undefined,
): CycloneDXDependency[] {
  const lists = new Map<string, readonly string[]>()
  for (const { dependsOn, unresolved } of readings) {
    if (dependsOn.length || (!stated?.length && !unresolved)) {
      const sorted = [...dependsOn].sort(compareCodeUnits)
      lists.set(canonicalJson(sorted), sorted)
    }
  }
  return Array.from(lists.values(), dependsOn => ({ dependsOn }))
}

type EntriesValue = CycloneDXOverlayValues['cyclonedx.dependencies']

// Entries in one order, each with its `dependsOn` sorted, so equivalent BOMs keep equal values.
function cycloneDXEntriesValue(entries: readonly CycloneDXDependency[]): EntriesValue | undefined {
  const [first, ...more] = inCanonicalOrder(
    entries.map(({ dependsOn, provides }): EntriesValue[number] => {
      const [target, ...targets] = [...dependsOn].sort(compareCodeUnits)
      return {
        ...(target === undefined ? {} : { dependsOn: [target, ...targets] }),
        ...(provides === undefined ? {} : { provides }),
      }
    }),
  )
  return first === undefined ? undefined : [first, ...more]
}

export function cycloneDXEntriesOf(value: EntriesValue): CycloneDXDependency[] {
  return value.map(({ dependsOn, provides }) => ({ dependsOn: dependsOn ?? [], ...(provides === undefined ? {} : { provides }) }))
}

// The entries to keep in `cyclonedx.dependencies`: none where the readings give them, decided without building them where that is plain.
function entriesToState(
  entries: CycloneDXEntries | undefined,
  stated: readonly SBOMCompleteness[] | undefined,
  services: ReadonlySet<string>,
): EntriesValue | undefined {
  if (entries === undefined) {
    return undefined
  }
  // Readings give one entry, so several are kept as stated.
  if (!('dependsOn' in entries)) {
    return cycloneDXEntriesValue(entries)
  }
  if (entries.provides === undefined && !entries.dependsOn.some(ref => services.has(ref)) && (entries.dependsOn.length > 0 || !stated?.length)) {
    return undefined
  }
  const value = cycloneDXEntriesValue([entries])
  const derived = cycloneDXEntriesValue(cycloneDXEntries(cycloneDXReadings(entries, stated, services), stated))
  return derived !== undefined && canonicalJson(value) === canonicalJson(derived) ? undefined : value
}

async function read<Values extends CycloneDXOverlayValues>(
  overlays: FactsSBOMOverlays<string, Values>,
  bom: CycloneDXBom,
  run: string,
  options: CycloneDXReadOptions,
): Promise<number> {
  const refs = bom.components.map(({ bomRef }) => bomRef)
  const completeness = cycloneDXCompleteness(bom.rest, new Set(refs))
  const services = cycloneDXServices(bom.rest['services'])
  const readingsOf = (ref: string) => cycloneDXReadings(bom.dependencies.get(ref), completeness.get(ref), services)
  return addSingleMemberProducer(
    overlays,
    {
      tool: CYCLONEDX_TOOL,
      source: options.source,
      run,
      group: CYCLONEDX_GROUP,
      root: bom.root === undefined ? CYCLONEDX_BOM_ROOT : { ref: bom.root },
      refs,
      idOf: ref => ref,
      readings: readingsOf,
    },
    (producer, packageAt) => {
      overlays.state('cyclonedx.bom', [producer], bom.rest)
      for (const { bomRef, members, parent } of bom.components) {
        const path = [producer, packageAt(bomRef)]
        for (const [member, value] of members) {
          if (member === 'purl' && value === bomRef) {
            overlays.state('cyclonedx.purlIsRef', path, true)
          } else {
            overlays.state(cycloneDXComponentOverlay(member), path, value)
          }
        }
        if (parent !== undefined) {
          overlays.state('cyclonedx.parent', path, parent)
        }
        const value = entriesToState(bom.dependencies.get(bomRef), completeness.get(bomRef), services)
        if (value !== undefined) {
          overlays.state('cyclonedx.dependencies', path, value)
        }
      }
    },
  )
}
