import { LockfileWorkspace, lockfileGraph } from '../lockfile/lockfile-encoding.js'
import { LockfileContents, defineLockfile } from '../lockfile/lockfile.js'
import { compareCodeUnits } from '../util/canonical-json.js'
import { CycloneDXError, parseCycloneDX } from './cyclonedx-bom.js'
import { cycloneDXComponentOverlay } from './cyclonedx-overlays.js'

import type { RichSBOMOverlays } from '../overlay/overlay.js'
import type { CycloneDXBom } from './cyclonedx-bom.js'
import type { CycloneDXOverlayValues } from './cyclonedx-overlays.js'

// Sources a read in progress holds: its scan of the store runs before it
// commits, so two reads of one source must not both pass it.
const reading = new WeakMap<object, Set<string | undefined>>()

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
  const { store } = overlays
  const sources = reading.get(store) ?? new Set<string | undefined>()
  reading.set(store, sources)
  if (sources.has(options.source) || holdsSource(overlays, options.source)) {
    throw new CycloneDXError(
      'sameProducer',
      `The store holds a BOM read from ${options.source ?? 'no source'}: two BOMs need sources of their own`,
    )
  }
  sources.add(options.source)
  try {
    return await read(overlays, bom, options)
  } finally {
    sources.delete(options.source)
  }
}

function holdsSource<Values extends CycloneDXOverlayValues>(
  overlays: RichSBOMOverlays<string, Values>,
  source: string | undefined,
): boolean {
  const { store } = overlays
  for (let node = 0; node < store.size; node++) {
    if (store.kindOf(node) !== 'producer') {
      continue
    }
    const stored = store.readStored(node)
    if (stored.kind === 'producer' && stored.tool === CYCLONEDX_TOOL && stored.source === source) {
      return true
    }
  }
  return false
}

async function read<Values extends CycloneDXOverlayValues>(
  overlays: RichSBOMOverlays<string, Values>,
  bom: CycloneDXBom,
  options: CycloneDXReadOptions,
): Promise<number> {
  const { store } = overlays
  const packageOf = new Map<string, number>()
  for (const { bomRef } of bom.components) {
    packageOf.set(bomRef, store.add({ kind: 'package', id: bomRef }))
  }
  const packageAt = (ref: string) => {
    const pkg = packageOf.get(ref)
    if (pkg === undefined) {
      throw new Error(`No package ${ref}`)
    }
    return pkg
  }

  const contents = new LockfileContents(store)
  const positions = new Map<string, number>()
  const subjects: number[] = []
  const position = (ref: string) => {
    let at = positions.get(ref)
    if (at === undefined) {
      at = subjects.length
      positions.set(ref, at)
      subjects.push(
        contents.content(
          ref === bom.root
            ? { member: ref }
            : bom.dependencies.has(ref)
              ? { package: packageAt(ref) }
              : { package: packageAt(ref), unresolved: true },
        ),
      )
    }
    return at
  }
  for (const { bomRef } of bom.components) {
    if (bomRef !== bom.root) {
      position(bomRef)
    }
  }
  const rootEntry = bom.dependencies.get(bom.root)
  // CycloneDX gives `dependsOn` no order; a group's `direct` has one.
  const direct = rootEntry && [...rootEntry.dependsOn].sort(compareCodeUnits).map(position)
  const children: number[][] = []
  // Visits the root's position too when a dependsOn adds it.
  for (const [ref, at] of positions) {
    const entry = ref === bom.root ? undefined : bom.dependencies.get(ref)
    children[at] = entry ? entry.dependsOn.map(position) : []
  }

  const encoder = new LockfileWorkspace(contents)
  const { groups } = await encoder.addMember(
    await lockfileGraph(subjects, children),
    direct ? [direct] : [],
  )
  const encoding = await encoder.finish()
  const batch = store.batch()
  const member = batch.reserve()
  const lockfile = defineLockfile(batch, contents, encoding, () => member)
  batch.define(member, {
    kind: 'member',
    key: bom.root,
    package: packageAt(bom.root),
    dependencyGroups: groups.map(id => {
      const group = lockfile.groups[id]
      if (!group) {
        throw new Error(`The lockfile encoding has no group ${id}`)
      }
      const { direct, replacements } = group
      return batch.add({
        kind: 'dependencyGroup',
        name: CYCLONEDX_GROUP,
        direct,
        replacements,
      })
    }),
  })
  const workspace = batch.add({
    kind: 'workspace',
    root: member,
    members: [member],
    unreached: lockfile.unreached,
  })
  const producerRef = batch.add({
    kind: 'producer',
    tool: CYCLONEDX_TOOL,
    ...(options.source === undefined ? {} : { source: options.source }),
    workspaces: [workspace],
  })
  const producer = (await batch.commit())(producerRef)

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
