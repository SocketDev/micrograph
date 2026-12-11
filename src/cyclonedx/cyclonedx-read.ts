import { addSingleMemberProducer } from '../lockfile/single-member-graph.js'
import { readOncePerSource } from '../store/source-reads.js'
import { CycloneDXError, cycloneDXCompleteness, parseCycloneDX } from './cyclonedx-bom.js'
import { cycloneDXComponentOverlay } from './cyclonedx-overlays.js'

import type { SingleMemberDependencies } from '../lockfile/single-member-graph.js'
import type { MicroSBOMOverlays } from '../overlay/overlay.js'
import type { SBOMCompleteness } from '../projection/sbom-projection.js'
import type { CycloneDXBom, CycloneDXDependency } from './cyclonedx-bom.js'
import type { CycloneDXOverlayValues } from './cyclonedx-overlays.js'

export const CYCLONEDX_TOOL = 'cyclonedx'
export const CYCLONEDX_GROUP = 'dependencies'

export type CycloneDXReadOptions = {
  // The BOM's path, relative to whatever the host reads it from.
  readonly source?: string
}

/**
 * Adds a CycloneDX JSON BOM to `overlays` as one producer, and returns the
 * producer's node.
 */
export async function addCycloneDX<Values extends CycloneDXOverlayValues>(
  overlays: MicroSBOMOverlays<string, Values>,
  json: unknown,
  options: CycloneDXReadOptions = {},
): Promise<number> {
  const bom = parseCycloneDX(json)
  return readOncePerSource(
    overlays.store,
    CYCLONEDX_TOOL,
    options.source,
    () =>
      new CycloneDXError(
        'sameProducer',
        `The store holds a BOM read from ${options.source ?? 'no source'}: two BOMs need sources of their own`,
      ),
    () => read(overlays, bom, options),
  )
}

/** The purl a component states, given its package's `id`, its bom-ref. */
export function cycloneDXPurl<P, Values extends CycloneDXOverlayValues>(
  overlays: MicroSBOMOverlays<P, Values>,
  path: readonly number[],
  bomRef: string,
): string | undefined {
  const purl: string | undefined = overlays.get('cyclonedx.purl', path)
  return overlays.get('cyclonedx.purlIsRef', path) === true ? bomRef : purl
}

export function cycloneDXDependencies(
  entries: ReadonlyMap<string, CycloneDXDependency>,
  completeness: ReadonlyMap<string, SBOMCompleteness>,
  ref: string,
): SingleMemberDependencies {
  const entry = entries.get(ref)
  const dependsOn = entry?.dependsOn ?? []
  const stated = completeness.get(ref)
  if (stated === 'incomplete') {
    return { dependsOn, unresolved: true, incomplete: true }
  }
  return stated === 'unknown' || (stated === undefined && entry === undefined)
    ? { dependsOn, unresolved: true }
    : { dependsOn }
}

async function read<Values extends CycloneDXOverlayValues>(
  overlays: MicroSBOMOverlays<string, Values>,
  bom: CycloneDXBom,
  options: CycloneDXReadOptions,
): Promise<number> {
  const refs = bom.components.map(({ bomRef }) => bomRef)
  const completeness = cycloneDXCompleteness(bom.rest, new Set(refs))
  const { producer, packageAt } = await addSingleMemberProducer(overlays.store, {
    tool: CYCLONEDX_TOOL,
    source: options.source,
    group: CYCLONEDX_GROUP,
    root: bom.root,
    refs,
    idOf: ref => ref,
    dependencies: ref => cycloneDXDependencies(bom.dependencies, completeness, ref),
  })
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
    const entry = bom.dependencies.get(bomRef)
    if (entry?.provides !== undefined) {
      overlays.state('cyclonedx.provides', path, entry.provides)
    }
    if (entry !== undefined && !entry.dependsOn.length && completeness.has(bomRef)) {
      overlays.state('cyclonedx.entry', path, true)
    }
  }
  return producer
}
