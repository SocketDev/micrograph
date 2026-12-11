import { describe, expect, it } from 'vitest'

import { addSingleMemberProducer, singleMemberGraph } from './single-member-graph.js'
import { MicroSBOMStore } from '../store/store.js'
import { MicroSBOMOverlays } from '../overlay/overlay.js'
import { MICRO_SBOM_OVERLAYS } from '../overlay/overlay-registry.js'

import type { SingleMemberDependencies, SingleMemberDocument, SingleMemberOverlays } from './single-member-graph.js'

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
  const { root, packages } = singleMemberGraph(store, producer, doc.group, unwritable)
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

  it('keeps a root whose dependencies are unknown', async () => {
    expect(await roundTrip(documentOf({ root: undefined, a: [] }))).toEqual({
      root: 'pkg:root',
      packages: [
        ['pkg:root', { dependsOn: [], unresolved: true }],
        ['pkg:a', []],
      ],
    })
  })

  it('refuses a group of another name', async () => {
    const store = new MicroSBOMStore((id: string) => id)
    const producer = await addSingleMemberProducer(overlaysOf(store), documentOf({ root: [] }), () => {})
    expect(() => singleMemberGraph(store, producer, 'other', unwritable)).toThrow('one group, other')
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
