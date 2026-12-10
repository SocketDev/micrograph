import { describe, expect, it } from 'vitest'

import { addSingleMemberProducer, singleMemberGraph } from './single-member-graph.js'
import { RichSBOMStore } from '../store/store.js'

import type { SingleMemberDocument } from './single-member-graph.js'

function unwritable(message: string): never {
  throw new Error(message)
}

function documentOf(
  dependencies: Record<string, readonly string[] | undefined>,
  idOf = (ref: string) => `pkg:${ref}`,
): SingleMemberDocument {
  return {
    tool: 'test',
    source: undefined,
    group: 'deps',
    root: 'root',
    refs: Object.keys(dependencies),
    idOf,
    dependsOn: ref => dependencies[ref],
  }
}

async function roundTrip(doc: SingleMemberDocument) {
  const store = new RichSBOMStore((id: string) => id)
  const { producer, packageAt } = await addSingleMemberProducer(store, doc)
  const { root, packages } = singleMemberGraph(store, producer, doc.group, unwritable)
  for (const ref of doc.refs) {
    expect(packages.get(doc.idOf(ref))?.node).toBe(packageAt(ref))
  }
  return { root, packages: [...packages].map(([id, { dependsOn }]) => [id, dependsOn]) }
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
        ['pkg:b', undefined],
        ['pkg:a', ['pkg:c', 'pkg:root']],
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
        ['pkg:root', undefined],
        ['pkg:a', []],
      ],
    })
  })

  it('refuses a group of another name', async () => {
    const store = new RichSBOMStore((id: string) => id)
    const { producer } = await addSingleMemberProducer(store, documentOf({ root: [] }))
    expect(() => singleMemberGraph(store, producer, 'other', unwritable)).toThrow('one group, other')
  })
})
