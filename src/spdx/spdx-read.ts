import { LockfileWorkspace, lockfileGraph } from '../lockfile/lockfile-encoding.js'
import { LockfileContents, defineLockfile } from '../lockfile/lockfile.js'
import { readOncePerSource } from '../store/source-reads.js'
import { compareCodeUnits } from '../util/canonical-json.js'
import { SPDXError, parseSPDX } from './spdx-document.js'

import type { RichSBOMOverlays } from '../overlay/overlay.js'
import type { SPDXDocument } from './spdx-document.js'
import type { SPDXOverlayValues } from './spdx-overlays.js'

export const SPDX_TOOL = 'spdx'
export const SPDX_GROUP = 'dependencies'

export type SPDXReadOptions = {
  // The document's path, relative to whatever the host reads it from.
  readonly source?: string
}

/** The package id of an element: SPDX 2.3, section 6.5, joins them with `#`. */
export function spdxPackageId(namespace: string, spdxId: string): string {
  return `${namespace}#${spdxId}`
}

export async function addSPDX<Values extends SPDXOverlayValues>(
  overlays: RichSBOMOverlays<string, Values>,
  json: unknown,
  options: SPDXReadOptions = {},
): Promise<number> {
  const doc = parseSPDX(json)
  return readOncePerSource(
    overlays.store,
    SPDX_TOOL,
    options.source,
    () =>
      new SPDXError(
        'sameProducer',
        `The store holds a document read from ${options.source ?? 'no source'}: two documents need sources of their own`,
      ),
    () => read(overlays, doc, options),
  )
}

async function read<Values extends SPDXOverlayValues>(
  overlays: RichSBOMOverlays<string, Values>,
  doc: SPDXDocument,
  options: SPDXReadOptions,
): Promise<number> {
  const { store } = overlays
  const idOf = (spdxId: string) => spdxPackageId(doc.namespace, spdxId)
  const packageOf = new Map<string, number>()
  for (const { spdxId } of doc.packages) {
    packageOf.set(spdxId, store.add({ kind: 'package', id: idOf(spdxId) }))
  }
  const packageAt = (spdxId: string) => {
    const pkg = packageOf.get(spdxId)
    if (pkg === undefined) {
      throw new Error(`No package ${spdxId}`)
    }
    return pkg
  }
  const dependenciesOf = (spdxId: string) => {
    const found = doc.dependencies.get(spdxId)
    if (!found) {
      throw new Error(`No dependencies of ${spdxId}`)
    }
    return found
  }
  const rootKey = idOf(doc.root)

  const contents = new LockfileContents(store)
  const positions = new Map<string, number>()
  const subjects: number[] = []
  const position = (spdxId: string) => {
    let at = positions.get(spdxId)
    if (at === undefined) {
      at = subjects.length
      positions.set(spdxId, at)
      subjects.push(
        contents.content(
          spdxId === doc.root
            ? { member: rootKey }
            : dependenciesOf(spdxId).unresolved
              ? { package: packageAt(spdxId), unresolved: true }
              : { package: packageAt(spdxId) },
        ),
      )
    }
    return at
  }
  for (const { spdxId } of doc.packages) {
    if (spdxId !== doc.root) {
      position(spdxId)
    }
  }
  const root = dependenciesOf(doc.root)
  // SPDX gives relationships no order; a group's `direct` has one.
  const direct = root.unresolved
    ? undefined
    : [...root.dependsOn].sort((x, y) => compareCodeUnits(idOf(x), idOf(y))).map(position)
  const children: number[][] = []
  // Visits the root's position too when a dependency adds it.
  for (const [spdxId, at] of positions) {
    children[at] = spdxId === doc.root ? [] : dependenciesOf(spdxId).dependsOn.map(position)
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
    key: rootKey,
    package: packageAt(doc.root),
    dependencyGroups: groups.map(id => {
      const group = lockfile.groups[id]
      if (!group) {
        throw new Error(`The lockfile encoding has no group ${id}`)
      }
      const { direct, replacements } = group
      return batch.add({ kind: 'dependencyGroup', name: SPDX_GROUP, direct, replacements })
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
    tool: SPDX_TOOL,
    ...(options.source === undefined ? {} : { source: options.source }),
    workspaces: [workspace],
  })
  const producer = (await batch.commit())(producerRef)

  overlays.state('spdx.document', [producer], doc.rest)
  if (doc.relationships.length) {
    overlays.state('spdx.relationships', [producer], doc.relationships)
  }
  for (const { spdxId, members } of doc.packages) {
    const path = [producer, packageAt(spdxId)]
    overlays.state('spdx.package', path, members)
    const { statements } = dependenciesOf(spdxId)
    if (statements.length) {
      overlays.state('spdx.dependencies', path, statements)
    }
  }
  return producer
}
