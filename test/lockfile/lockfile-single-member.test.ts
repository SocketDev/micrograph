import { describe, expect, it } from 'vitest'

import { LockfileWorkspace, addSingleMemberProducer, lockfileGraph, singleMemberGraph } from '../../src/lockfile/lockfile.js'
import { MicroSBOMStore } from '../../src/store/store.js'
import { MicroSBOMOverlays } from '../../src/overlay/overlay.js'
import { MICRO_SBOM_OVERLAYS } from '../../src/overlay/overlay-registry.js'

import type {
  LockfileGraph,
  LockfileMemberInput,
  SingleMemberDependencies,
  SingleMemberDocument,
  SingleMemberOverlays,
} from '../../src/lockfile/lockfile.js'

function unwritable(message: string): never {
  throw new Error(message)
}

// A list alone states all; `undefined` states nothing.
type Stated = readonly string[] | SingleMemberDependencies | undefined

function documentOf(
  dependencies: Record<string, Stated>,
  idOf = (ref: string) => `pkg:${ref}`,
): SingleMemberDocument {
  const statedOf = (ref: string): SingleMemberDependencies => {
    const stated = dependencies[ref]
    if (stated === undefined) {
      return { dependsOn: [], unresolved: true }
    }
    return 'dependsOn' in stated ? stated : { dependsOn: stated }
  }
  return {
    tool: 'test',
    source: undefined,
    run: 'r',
    group: 'deps',
    root: 'root',
    refs: Object.keys(dependencies),
    idOf,
    dependencies: statedOf,
  }
}

function overlaysOf(store: MicroSBOMStore<string>): SingleMemberOverlays {
  return { store, atomically: write => write() }
}

async function roundTrip(doc: SingleMemberDocument) {
  const store = new MicroSBOMStore((id: string) => id)
  const nodes = new Map<string, number>()
  const producer = await addSingleMemberProducer(overlaysOf(store), doc, (_, packageAt) => {
    for (const ref of doc.refs) {
      nodes.set(ref, packageAt(ref))
    }
  })
  const { root, packages } = await singleMemberGraph(store, producer, doc.group, unwritable)
  for (const ref of doc.refs) {
    expect(packages.get(doc.idOf(ref))?.node).toBe(nodes.get(ref))
  }
  return {
    root,
    packages: [...packages].map(([id, { dependencies }]) =>
      dependencies.unresolved ? [id, dependencies] : [id, dependencies.dependsOn],
    ),
  }
}

describe('single-member graphs', () => {
  it('reads back what was added, unreached and unresolved packages included', async () => {
    const dependencies = {
      root: ['b', 'a'],
      a: ['c', 'root'],
      b: undefined,
      c: [],
      lone: ['c'],
    }
    expect(await roundTrip(documentOf(dependencies))).toEqual({
      root: 'pkg:root',
      packages: [
        ['pkg:root', ['pkg:a', 'pkg:b']],
        ['pkg:lone', ['pkg:c']],
        ['pkg:c', []],
        ['pkg:b', { dependsOn: [], unresolved: true }],
        ['pkg:a', ['pkg:c', 'pkg:root']],
      ],
    })
  })

  it('reads back dependencies that may be more, or are more, than those listed', async () => {
    const dependencies = {
      root: { dependsOn: ['a'], unresolved: true, incomplete: true },
      a: { dependsOn: ['b'], unresolved: true },
      b: { dependsOn: [], unresolved: true, incomplete: true },
    } satisfies Record<string, SingleMemberDependencies>
    expect(await roundTrip(documentOf(dependencies))).toEqual({
      root: 'pkg:root',
      packages: [
        ['pkg:root', { dependsOn: ['pkg:a'], unresolved: true, incomplete: true }],
        ['pkg:a', { dependsOn: ['pkg:b'], unresolved: true }],
        ['pkg:b', { dependsOn: [], unresolved: true, incomplete: true }],
      ],
    })
  })

  it('orders direct dependencies by package id, not by ref', async () => {
    const reversed = (ref: string) => `pkg:${[...ref].reverse().join('')}`
    const { packages } = await roundTrip(documentOf({ root: ['ab', 'ba'], ab: [], ba: [] }, reversed))
    expect(packages[0]).toEqual(['pkg:toor', ['pkg:ab', 'pkg:ba']])
  })

  it('reads back a dependency on the root, flagged as the root is', async () => {
    const dependencies = {
      root: { dependsOn: ['a'], unresolved: true },
      a: { dependsOn: ['root'] },
    } satisfies Record<string, SingleMemberDependencies>
    expect(await roundTrip(documentOf(dependencies))).toEqual({
      root: 'pkg:root',
      packages: [
        ['pkg:root', { dependsOn: ['pkg:a'], unresolved: true }],
        ['pkg:a', ['pkg:root']],
      ],
    })
  })

  it('keeps a root whose dependencies are unknown', async () => {
    expect(await roundTrip(documentOf({ root: undefined, a: [] }))).toEqual({
      root: 'pkg:root',
      packages: [
        ['pkg:root', { dependsOn: [], unresolved: true }],
        ['pkg:a', []],
      ],
    })
  })

  type Member = LockfileMemberInput & { readonly graph: LockfileGraph }

  async function producerOf(store: MicroSBOMStore<string>, ...workspaces: Member[][]): Promise<number> {
    const listed: number[] = []
    for (const members of workspaces) {
      const workspace = new LockfileWorkspace(store)
      for (const { graph, ...member } of members) {
        await workspace.addMember(member, graph)
      }
      listed.push((await workspace.commit(members[0]?.key ?? '')).workspace)
    }
    return store.add({ kind: 'producer', tool: 't', workspaces: listed })
  }

  const none = lockfileGraph([], [])

  it.each<[string, (store: MicroSBOMStore<string>, root: number, a: number) => Promise<number>, string]>([
    ['a node that is no producer', async (_, root) => root, 'Node 0 is not a producer'],
    [
      'two workspaces',
      (store, root, a) =>
        producerOf(
          store,
          [{ key: 'pkg:root', package: root, groups: [], graph: none }],
          [{ key: 'pkg:a', package: a, groups: [], graph: none }],
        ),
      'The producer is not one workspace',
    ],
    [
      'two members',
      (store, root) =>
        producerOf(store, [
          { key: 'pkg:root', package: root, groups: [], graph: none },
          { key: 'lib', groups: [], graph: none },
        ]),
      'The workspace is not one member with a package',
    ],
    [
      'a member with no package',
      store => producerOf(store, [{ key: 'pkg:root', groups: [], graph: none }]),
      'The workspace is not one member with a package',
    ],
    [
      "a key that is not its package's id",
      (store, root) => producerOf(store, [{ key: 'app', package: root, groups: [], graph: none }]),
      'The root member app is not package pkg:root',
    ],
    [
      'two groups',
      (store, root) =>
        producerOf(store, [
          {
            key: 'pkg:root',
            package: root,
            groups: [
              { name: 'deps', direct: [] },
              { name: 'test', direct: [] },
            ],
            graph: none,
          },
        ]),
      'The root member has one group, deps, with no replacements',
    ],
    [
      "a module dependency listing other than the root's group",
      (store, root, a) =>
        producerOf(store, [
          {
            key: 'pkg:root',
            package: root,
            groups: [{ name: 'deps', direct: [1] }],
            graph: lockfileGraph([{ member: 'pkg:root' }, { package: a }], [[], [0]]),
          },
        ]),
      'A module dependency on pkg:root lists or flags other than its group',
    ],
    [
      "a module dependency flagged otherwise than the root's group",
      (store, root, a) =>
        producerOf(store, [
          {
            key: 'pkg:root',
            package: root,
            groups: [{ name: 'deps', direct: [1] }],
            graph: lockfileGraph([{ member: 'pkg:root', unresolved: true }, { package: a }], [[1], [0]]),
          },
        ]),
      'A module dependency on pkg:root lists or flags other than its group',
    ],
    [
      'a dependency on its own package',
      (store, root) =>
        producerOf(store, [
          {
            key: 'pkg:root',
            package: root,
            groups: [{ name: 'deps', direct: [0] }],
            graph: lockfileGraph([{ package: root }], [[]]),
          },
        ]),
      'Package pkg:root has two dependencies',
    ],
  ])('refuses %s', async (_, producerIn, message) => {
    const store = new MicroSBOMStore((id: string) => id)
    const root = store.add({ kind: 'package', id: 'pkg:root' })
    const a = store.add({ kind: 'package', id: 'pkg:a' })
    const producer = await producerIn(store, root, a)
    await expect(singleMemberGraph(store, producer, 'deps', unwritable)).rejects.toThrow(new Error(message))
  })

  it('refuses a group of another name', async () => {
    const store = new MicroSBOMStore((id: string) => id)
    const producer = await addSingleMemberProducer(overlaysOf(store), documentOf({ root: [] }), () => {})
    await expect(singleMemberGraph(store, producer, 'other', unwritable)).rejects.toThrow('one group, other')
  })

  it('leaves the store and overlays as they were when stating a value throws', async () => {
    const store = new MicroSBOMStore((id: string) => id)
    const overlays = new MicroSBOMOverlays(store, MICRO_SBOM_OVERLAYS)
    const before = JSON.stringify(await overlays.document())
    const doc = documentOf({ root: ['a'], a: [] })
    await expect(
      addSingleMemberProducer(overlays, doc, producer => {
        overlays.set('producer', [producer], { name: 'example-tool' })
        throw new Error('refused')
      }),
    ).rejects.toThrow('refused')
    expect(store.size).toBe(0)
    expect(JSON.stringify(await overlays.document())).toBe(before)
    const fresh = new MicroSBOMStore((id: string) => id)
    expect(await addSingleMemberProducer(overlaysOf(store), doc, () => {})).toBe(
      await addSingleMemberProducer(overlaysOf(fresh), doc, () => {}),
    )
    expect(store.size).toBe(fresh.size)
  })
})
