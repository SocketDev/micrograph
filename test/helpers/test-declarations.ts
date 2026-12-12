import { MICRO_SBOM_SPEC, isObject } from '../../src/format/document.js'
import { MICRO_SBOM_BUILT_INS } from '../../src/format/micro-sbom-built-ins.js'
import { graphMemberKey } from '../../src/graph/graph-spec.js'
import { GraphOverlayOwners, graphKeyedRecord } from '../../src/overlay/overlay-declarations.js'
import { graphDeclarationsOf } from '../../src/overlay/overlay.js'

import type { GraphRecordBlock } from '../../src/graph/graph-spec.js'
import type { GraphDeclarationRecord } from '../../src/overlay/overlay-declarations.js'
import type { GraphOverlayRegistry } from '../../src/overlay/overlay-registry.js'

/** A record list (`test-record-list.ts`) declared as a writer of `registry` declares it. */
export function declaredIn<Values>(
  registry: GraphOverlayRegistry<Values>,
  given: readonly unknown[],
): unknown[] {
  const owners = GraphOverlayOwners.of(registry, MICRO_SBOM_BUILT_INS)
  const doc = given.flatMap(record => {
    if (!isObject(record)) {
      return [record]
    }
    if (record['type'] === MICRO_SBOM_SPEC.declarations.name) {
      return []
    }
    const { declaration: _, ...rest } = record
    return [rest]
  })
  const isOverlay = (record: unknown) =>
    isObject(record) && record['type'] === MICRO_SBOM_SPEC.overlays.name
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
  const placed = graphDeclarationsOf(MICRO_SBOM_SPEC, owners, keys)
  return [
    ...doc.slice(0, start),
    ...placed.records.map(({ uses, ...record }) => ({
      type: MICRO_SBOM_SPEC.declarations.name,
      ...record,
      ...(uses ? { uses: uses.map(use => start + use) } : {}),
    })),
    ...doc.slice(start).map(record => {
      const declared = ownerOf(record)?.declared
      return declared && isObject(record)
        ? { ...record, declaration: start + placed.position(declared) }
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
  return graphDeclarationsOf(MICRO_SBOM_SPEC, owners, keys).records
}

/** A micrograph's declarations written anew, as a writer of `registry` declares its records. */
export function declaredDocument<Values>(
  registry: GraphOverlayRegistry<Values>,
  doc: unknown,
): { [member: string]: unknown } {
  if (!isObject(doc)) {
    throw new TypeError('The document is no object')
  }
  const spec = MICRO_SBOM_SPEC
  const owners = GraphOverlayOwners.of(registry, MICRO_SBOM_BUILT_INS)
  const records = (key: string): unknown[] => {
    const block = doc[key]
    return Array.isArray(block) ? block : []
  }
  const chunks = spec.chunks.key
  const overlays = spec.overlays.key
  const blocks = new Map([
    [chunks, spec.chunks],
    [overlays, spec.overlays],
  ])
  const ownerOf = (block: GraphRecordBlock, record: unknown) => {
    const name = isObject(record) ? record[graphMemberKey(block.keys, 'name')] : undefined
    return typeof name === 'string' ? owners.ownerOfSpot(name) : undefined
  }
  const keys = new Set<string>()
  for (const [key, block] of blocks) {
    for (const record of records(key)) {
      const owner = ownerOf(block, record)
      if (owner?.declared) {
        keys.add(owner.key)
      }
    }
  }
  const placed = graphDeclarationsOf(spec, owners, keys)
  const declare = (block: GraphRecordBlock) => (record: unknown) => {
    if (!isObject(record)) {
      return record
    }
    const declarationKey = graphMemberKey(block.keys, 'declaration')
    const { [declarationKey]: _, ...rest } = record
    const declared = ownerOf(block, record)?.declared
    return declared ? { ...rest, [declarationKey]: placed.position(declared) } : rest
  }
  const declarations = placed.records.map(record => graphKeyedRecord(spec.declarations, record))
  const out: { [member: string]: unknown } = {}
  for (const [member, value] of Object.entries(doc)) {
    if (member === spec.declarations.key) {
      continue
    }
    if (member === chunks || (member === overlays && !(chunks in doc))) {
      if (declarations.length) {
        out[spec.declarations.key] = declarations
      }
    }
    const block = blocks.get(member)
    out[member] = block ? records(member).map(declare(block)) : value
  }
  return out
}
