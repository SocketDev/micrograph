import { addSingleMemberProducer } from '../lockfile/single-member-graph.js'
import { readOncePerSource } from '../store/source-reads.js'
import { CycloneDXError, parseCycloneDX } from './cyclonedx-bom.js'
import { cycloneDXComponentOverlay } from './cyclonedx-overlays.js'

import type { RichSBOMOverlays } from '../overlay/overlay.js'
import type { CycloneDXBom } from './cyclonedx-bom.js'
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
  overlays: RichSBOMOverlays<string, Values>,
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

async function read<Values extends CycloneDXOverlayValues>(
  overlays: RichSBOMOverlays<string, Values>,
  bom: CycloneDXBom,
  options: CycloneDXReadOptions,
): Promise<number> {
  const { producer, packageAt } = await addSingleMemberProducer(overlays.store, {
    tool: CYCLONEDX_TOOL,
    source: options.source,
    group: CYCLONEDX_GROUP,
    root: bom.root,
    refs: bom.components.map(({ bomRef }) => bomRef),
    idOf: ref => ref,
    dependsOn: ref => bom.dependencies.get(ref)?.dependsOn,
  })
  overlays.state('cyclonedx.bom', [producer], bom.rest)
  for (const { bomRef, members, parent } of bom.components) {
    const path = [producer, packageAt(bomRef)]
    for (const [member, value] of members) {
      overlays.state(cycloneDXComponentOverlay(member), path, value)
    }
    if (parent !== undefined) {
      overlays.state('cyclonedx.parent', path, parent)
    }
    const provides = bom.dependencies.get(bomRef)?.provides
    if (provides !== undefined) {
      overlays.state('cyclonedx.provides', path, provides)
    }
  }
  return producer
}
