import { MICRO_SBOM_SPEC, isObject } from '../format/document.js'
import { MICRO_SBOM_BUILT_INS } from '../format/micro-sbom-built-ins.js'
import { GraphOverlayOwners } from '../overlay/overlay-declarations.js'
import { graphDeclarationsOf } from '../overlay/overlay.js'

import type { GraphDeclarationRecord } from '../overlay/overlay-declarations.js'
import type { GraphOverlayRegistry } from '../overlay/overlay-registry.js'

/** `doc` declared as a writer of `registry` declares it. */
export function declaredIn<Values>(
  registry: GraphOverlayRegistry<Values>,
  given: readonly unknown[],
): unknown[] {
  const owners = GraphOverlayOwners.of(registry, MICRO_SBOM_BUILT_INS)
  const doc = given.flatMap(record => {
    if (!isObject(record)) {
      return [record]
    }
    if (record[MICRO_SBOM_SPEC.typeMember] === MICRO_SBOM_SPEC.declarationType) {
      return []
    }
    const { declaration: _, ...rest } = record
    return [rest]
  })
  const isOverlay = (record: unknown) =>
    isObject(record) && record[MICRO_SBOM_SPEC.typeMember] === 'overlay'
  const found = doc.findIndex(isOverlay)
  const start = found < 0 ? doc.length : found
  const ownerOf = (record: unknown) => {
    const name = isObject(record) ? record['name'] : undefined
    return isOverlay(record) && typeof name === 'string'
      ? owners.ownerOfSpot(name)
      : undefined
  }
  const keys = new Set<string>()
  for (const record of doc) {
    const owner = ownerOf(record)
    if (owner?.declared) {
      keys.add(owner.key)
    }
  }
  const placed = graphDeclarationsOf(MICRO_SBOM_SPEC, owners, keys, start)
  return [
    ...doc.slice(0, start),
    ...placed.records.map(record => ({
      [MICRO_SBOM_SPEC.typeMember]: MICRO_SBOM_SPEC.declarationType,
      ...record,
    })),
    ...doc.slice(start).map(record => {
      const declared = ownerOf(record)?.declared
      return declared && isObject(record)
        ? { ...record, declaration: placed.position(declared) }
        : record
    }),
  ]
}

export function macrographDeclarations<Values>(
  registry: GraphOverlayRegistry<Values>,
  names: Iterable<string>,
): readonly GraphDeclarationRecord[] {
  const owners = GraphOverlayOwners.of(registry, MICRO_SBOM_BUILT_INS)
  const keys = [...names].filter(name => owners.owner(name)?.declared)
  return graphDeclarationsOf(MICRO_SBOM_SPEC, owners, keys, 0).records
}
