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
  SingleMemberDocumentRoot,
  SingleMemberOverlays,
  SingleMemberRoot,
} from '../../src/lockfile/lockfile.js'

function unwritable(message: string): never {
  throw new Error(message)
}

const DOCUMENT: SingleMemberDocumentRoot = { key: 'document', readings: [{ dependsOn: [], unresolved: true }] }

// A list alone states all; `undefined` states nothing; a list of readings states each.
type Stated = readonly string[] | SingleMemberDependencies | readonly SingleMemberDependencies[] | undefined

function readingsOf(stated: Stated): readonly SingleMemberDependencies[] {
  if (stated === undefined) {
    return [{ dependsOn: [], unresolved: true }]
  }
  if ('dependsOn' in stated) {
    return [stated]
  }
  return stated.every(item => typeof item === 'string') ? [{ dependsOn: stated.filter(item => typeof item === 'string') }] : stated.filter(item => typeof item !== 'string')
}

function documentOf(
  dependencies: Record<string, Stated>,
  idOf = (ref: string) => `pkg:${ref}`,
  root: SingleMemberRoot = { ref: 'root' },
): SingleMemberDocument {
  return {
    tool: 'test',
    source: undefined,
    run: 'r',
    group: 'deps',
    root,
    refs: Object.keys(dependencies),
    idOf,
    readings: ref => readingsOf(dependencies[ref]),
  }
}

function overlaysOf(store: MicroSBOMStore<string>): SingleMemberOverlays {
  return { store, atomically: write => write() }
}

// A package of one complete reading as its list, of others as its readings.
function compact(readings: readonly SingleMemberDependencies[]) {
  const [only, ...more] = readings
  return only && !more.length && !only.unresolved ? only.dependsOn : readings
}

async function roundTrip(doc: SingleMemberDocument) {
  const store = new MicroSBOMStore((id: string) => id)
  const nodes = new Map<string, number>()
  const producer = await addSingleMemberProducer(overlaysOf(store), doc, (_, packageAt) => {
    for (const ref of doc.refs) {
      nodes.set(ref, packageAt(ref))
    }
  })
  const { root, packages } = await singleMemberGraph(store, producer, doc.group, 'key' in doc.root ? doc.root : DOCUMENT, unwritable)
  for (const ref of doc.refs) {
    expect(packages.get(doc.idOf(ref))?.node).toBe(nodes.get(ref))
  }
  return {
    root,
    packages: [...packages].map(([id, { readings }]) => [id, compact(readings)]),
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
        ['pkg:b', [{ dependsOn: [], unresolved: true }]],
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
        ['pkg:root', [{ dependsOn: ['pkg:a'], unresolved: true, incomplete: true }]],
        ['pkg:a', [{ dependsOn: ['pkg:b'], unresolved: true }]],
        ['pkg:b', [{ dependsOn: [], unresolved: true, incomplete: true }]],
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
        ['pkg:root', [{ dependsOn: ['pkg:a'], unresolved: true }]],
        ['pkg:a', ['pkg:root']],
      ],
    })
  })

  it('keeps a root whose dependencies are unknown', async () => {
    expect(await roundTrip(documentOf({ root: undefined, a: [] }))).toEqual({
      root: 'pkg:root',
      packages: [
        ['pkg:root', [{ dependsOn: [], unresolved: true }]],
        ['pkg:a', []],
      ],
    })
  })

  it('keeps each reading of a package, and depends on every reading of what it lists', async () => {
    const dependencies = {
      root: ['a'],
      a: [{ dependsOn: ['b'] }, { dependsOn: ['c'] }, { dependsOn: ['c'], unresolved: true }],
      b: [],
      c: undefined,
    } satisfies Record<string, Stated>
    expect(await roundTrip(documentOf(dependencies))).toEqual({
      root: 'pkg:root',
      packages: [
        ['pkg:root', ['pkg:a']],
        ['pkg:a', [{ dependsOn: ['pkg:c'], unresolved: true }, { dependsOn: ['pkg:c'] }, { dependsOn: ['pkg:b'] }]],
        ['pkg:c', [{ dependsOn: [], unresolved: true }]],
        ['pkg:b', []],
      ],
    })
  })

  it('gives a root of several readings a group for each, a dependency on it a module dependency for each', async () => {
    const dependencies = {
      root: [{ dependsOn: ['a'], unresolved: true }, { dependsOn: [] }],
      a: ['root'],
    } satisfies Record<string, Stated>
    const doc = documentOf(dependencies)
    expect(await roundTrip(doc)).toEqual({
      root: 'pkg:root',
      packages: [
        ['pkg:root', [{ dependsOn: [] }, { dependsOn: ['pkg:a'], unresolved: true }]],
        ['pkg:a', ['pkg:root']],
      ],
    })
    const store = new MicroSBOMStore((id: string) => id)
    await addSingleMemberProducer(overlaysOf(store), doc, () => {})
    const groups = (await store.document()).g ?? []
    expect(groups.map(group => group.n)).toEqual(['deps', 'deps.2'])
  })

  it('writes a root that is no package by its key', async () => {
    const dependencies = { one: ['two'], two: [], three: undefined } satisfies Record<string, Stated>
    expect(await roundTrip(documentOf(dependencies, undefined, DOCUMENT))).toEqual({
      root: undefined,
      packages: [
        ['pkg:one', ['pkg:two']],
        ['pkg:two', []],
        ['pkg:three', [{ dependsOn: [], unresolved: true }]],
      ],
    })
    const store = new MicroSBOMStore((id: string) => id)
    const producer = await addSingleMemberProducer(overlaysOf(store), documentOf(dependencies, undefined, DOCUMENT), () => {})
    await expect(singleMemberGraph(store, producer, 'deps', { key: 'document', readings: [{ dependsOn: [] }] }, unwritable)).rejects.toThrow(
      new Error('The root member document is neither a package nor the document'),
    )
  })

  it.each([
    ['a package', 'a', new Error('a has no reading')],
    ['the root', 'root', new Error('The root pkg:root has no reading')],
  ])('refuses %s of no reading', async (_, empty, error) => {
    const doc = documentOf({ root: ['a'], a: [] })
    const store = new MicroSBOMStore((id: string) => id)
    await expect(
      addSingleMemberProducer(overlaysOf(store), { ...doc, readings: ref => (ref === empty ? [] : doc.readings(ref)) }, () => {}),
    ).rejects.toThrow(error)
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
      (store, root) =>
        producerOf(
          store,
          [{ key: 'pkg:root', package: root, groups: [{ name: 'deps', direct: [] }], graph: none }],
          [{ key: 'lib', groups: [{ name: 'deps', direct: [] }], graph: none }],
        ),
      'The producer does not list one workspace',
    ],
    [
      'two members',
      (store, root) =>
        producerOf(store, [
          { key: 'pkg:root', package: root, groups: [], graph: none },
          { key: 'lib', groups: [], graph: none },
        ]),
      'The workspace is not one member',
    ],
    [
      'a member with no group',
      (store, root) => producerOf(store, [{ key: 'pkg:root', package: root, groups: [], graph: none }]),
      'The root member has no group deps',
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
      "The root member's groups are not deps, deps.2, … in order, with no replacements",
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
      'A module dependency on pkg:root lists or flags other than its groups',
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
      'A module dependency on pkg:root lists or flags other than its groups',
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
      'A dependency on pkg:root, the root, is not a module dependency',
    ],
  ])('refuses %s', async (_, producerIn, message) => {
    const store = new MicroSBOMStore((id: string) => id)
    const root = store.add({ kind: 'package', id: 'pkg:root' })
    const a = store.add({ kind: 'package', id: 'pkg:a' })
    const producer = await producerIn(store, root, a)
    await expect(singleMemberGraph(store, producer, 'deps', DOCUMENT, unwritable)).rejects.toThrow(new Error(message))
  })

  it('refuses a group of another name', async () => {
    const store = new MicroSBOMStore((id: string) => id)
    const producer = await addSingleMemberProducer(overlaysOf(store), documentOf({ root: [] }), () => {})
    await expect(singleMemberGraph(store, producer, 'other', DOCUMENT, unwritable)).rejects.toThrow('groups are not other, other.2')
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
