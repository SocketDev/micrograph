import { describe, expect, it } from 'vitest'

import { LockfileWorkspace, lockfileGraph } from './lockfile-encoding.js'
import { LockfileContents, defineLockfile } from './lockfile.js'
import { MICRO_SBOM_OVERLAYS } from '../overlay/overlay-registry.js'
import { newStore, pkg, storedPackageId } from '../testing/test-utils.js'
import { validateMicroSBOM } from '../format/validate.js'
import { MICRO_SBOM_SPEC } from '../format/document.js'
import { nodeListOf } from '../testing/test-record-list.js'

describe('LockfileContents', () => {
  it('gives an unresolved package a content of its own, under its package', () => {
    const store = newStore()
    const k = store.add(pkg('pkg:npm/k@1'))
    const contents = new LockfileContents(storedPackageId(store))
    const resolved = contents.content({ package: k })
    const unresolved = contents.content({ package: k, unresolved: true })
    expect(unresolved).not.toBe(resolved)
    expect(contents.content({ package: k, unresolved: true })).toBe(unresolved)
    expect(contents.labelOf(unresolved)).toBe(contents.labelOf(resolved))
    expect(contents.compareContents(resolved, unresolved)).toBeLessThan(0)
  })

  it('gives an incomplete package a content of its own, after its unresolved one', () => {
    const store = newStore()
    const k = store.add(pkg('pkg:npm/k@1'))
    const contents = new LockfileContents(storedPackageId(store))
    const unresolved = contents.content({ package: k, unresolved: true })
    const incomplete = contents.content({ package: k, unresolved: true, incomplete: true })
    expect(incomplete).not.toBe(unresolved)
    expect(contents.of(incomplete).subject).toEqual({ package: k, unresolved: true, incomplete: true })
    expect(contents.labelOf(incomplete)).toBe(contents.labelOf(unresolved))
    expect(contents.compareContents(unresolved, incomplete)).toBeLessThan(0)
  })

  it('writes a package one group resolves and another does not as one replacement', async () => {
    const store = newStore()
    const p = store.add(pkg('pkg:npm/p@1'))
    const k = store.add(pkg('pkg:npm/k@1'))
    const contents = new LockfileContents(storedPackageId(store))
    const encoder = new LockfileWorkspace(contents)
    const graph = [
      contents.content({ package: p }),
      contents.content({ package: k }),
      contents.content({ package: p }),
      contents.content({ package: k, unresolved: true }),
    ]
    const { groups } = await encoder.addMember(
      await lockfileGraph(graph, [[1], [], [3], []]),
      [[0], [2]],
    )
    const encoding = await encoder.finish()
    const batch = store.batch()
    const member = batch.reserve()
    const lockfile = defineLockfile(batch, contents, encoding, () => member)
    batch.define(member, {
      kind: 'member',
      key: 'app',
      dependencyGroups: groups.map((id, index) => {
        const { direct = [], replacements = [] } = lockfile.groups[id] ?? {}
        return batch.add({
          kind: 'dependencyGroup',
          name: index ? 'test' : 'main',
          direct,
          replacements,
        })
      }),
    })
    const workspace = batch.add({
      kind: 'workspace',
      root: member,
      members: [member],
    })
    batch.add({ kind: 'producer', tool: 'npm', workspaces: [workspace] })
    await batch.commit()
    const doc = await store.document()
    const nodes = nodeListOf(MICRO_SBOM_SPEC, doc)
    expect(nodes.filter(({ type }) => type === 'dependency')).toEqual([
      { type: 'dependency', package: 0 },
      { type: 'dependency', package: 1, dependsOn: [2] },
      { type: 'dependency', package: 0, unresolved: true },
    ])
    expect(nodes.filter(({ type }) => type === 'replacement')).toEqual([
      { type: 'replacement', from: 2, to: 4 },
    ])
    expect(await validateMicroSBOM(doc, MICRO_SBOM_OVERLAYS)).toEqual([])
  })
})
