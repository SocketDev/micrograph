import { describe, expect, it } from 'vitest'

import atlasJson from '../testing/test-atlas-spec.json' with { type: 'json' }
import { isObject } from '../format/document.js'
import { compileGraphSpec } from './graph-spec.js'
import { GraphDocumentStore } from './graph-store.js'
import { GraphRecordError } from './graph-validate.js'
import { GraphOverlayError, GraphOverlays } from '../overlay/overlay.js'
import { defineGraphOverlayRegistry } from '../overlay/overlay-registry.js'
import { ATLAS_OVERLAY_SPECS } from '../testing/test-atlas-overlays.generated.js'
import { ATLAS_BUILT_INS } from '../testing/test-atlas-docs.js'

const ATLAS = compileGraphSpec(atlasJson)
const ATLAS_OVERLAYS = defineGraphOverlayRegistry(ATLAS_OVERLAY_SPECS)

// One route from A to B, listed by regions north and south.
function atlas(): unknown[] {
  return [
    { is: 'atlas-header', spec: 'atlas', version: 1 },
    { is: 'place', code: 'A' },
    { is: 'place', code: 'B' },
    { is: 'stop', place: 2 },
    { is: 'stop', place: 1, next: [3] },
    { is: 'route', label: 'main', starts: [4] },
    { is: 'region', name: 'north', routes: [5] },
    { is: 'region', name: 'south', routes: [5] },
    { is: 'map', title: 't', regions: [6, 7] },
  ]
}

async function overlaysOf(doc: readonly unknown[]) {
  return GraphOverlays.read(
    await GraphDocumentStore.read(ATLAS, doc),
    doc,
    ATLAS_OVERLAYS,
    ATLAS_BUILT_INS,
  )
}

describe('overlays on a document of another format', () => {
  it('writes and reads back values of every subject kind', async () => {
    const overlays = await overlaysOf(atlas())
    overlays.set('atlas.scenic', [8, 6, 5], true)
    overlays.set('atlas.toll', [8, 7, 5, 3], 2)
    overlays.set('atlas.open', [8, 6], 'winter')
    overlays.set('atlas.open', [8, 6], 'summer')
    overlays.set('atlas.closed', [2], true)
    const doc = await overlays.document()
    expect(doc.slice(0, 9)).toEqual(atlas())
    expect(doc.slice(9, 14).map(record => isObject(record) && [record['is'], record['name']])).toEqual([
      ['declaration', 'atlas.closed'],
      ['declaration', 'atlas.scenic'],
      ['declaration', 'atlas.toll'],
      ['declaration', 'season'],
      ['declaration', 'atlas.open'],
    ])
    expect(doc.slice(14).map(record => isObject(record) && record['name'])).toEqual(
      ['atlas.closed', 'atlas.scenic', 'atlas.toll', 'atlas.open', 'atlas.open/'],
    )
    expect(doc.slice(14).every(record => isObject(record) && record['is'] === 'note')).toBe(true)
    const read = await overlaysOf(doc)
    expect(read.get('atlas.scenic', [8, 6, 5])).toBe(true)
    expect(read.get('atlas.scenic', [8, 7, 5])).toBeUndefined()
    expect(read.get('atlas.toll', [8, 7, 5, 3])).toBe(2)
    expect(read.all('atlas.open', [8, 6])).toEqual(['summer', 'winter'])
    expect(read.get('atlas.closed', [2])).toBe(true)
    expect(await read.encode()).toEqual(await overlays.encode())
  })

  it('holds what it reads, by position', async () => {
    const overlays = await overlaysOf(atlas())
    overlays.set('atlas.toll', [8, 6, 5, 4], 1)
    overlays.set('atlas.toll', [8, 7, 5, 4], 3)
    const read = await overlaysOf(await overlays.document())
    const found: [number[], string][] = []
    await read.forEachText('atlas.toll', (positions, text) => {
      found.push([[...positions], text])
    })
    expect(found).toEqual([
      [[8, 6, 5, 4], '1'],
      [[8, 7, 5, 4], '3'],
    ])
    expect(read.subjectOf('atlas.toll')).toBe('leg')
    expect(read.subjectOf('atlas.fare')).toBeUndefined()
  })

  it('refuses a document that breaks its spec', async () => {
    const doc = atlas()
    doc[5] = { is: 'route', label: 'main', starts: [2] }
    await expect(GraphDocumentStore.read(ATLAS, doc)).rejects.toThrow(
      GraphRecordError,
    )
    await expect(GraphDocumentStore.read(ATLAS, doc)).rejects.toMatchObject({
      rule: 'A3',
    })
  })

  it('refuses a value its declaration refuses', async () => {
    const overlays = await overlaysOf(atlas())
    overlays.set('atlas.toll', [8, 6, 5, 4], 1)
    const doc = (await overlays.document()).map(record =>
      isObject(record) && record['name'] === 'atlas.toll'
        ? { ...record, entries: [-1] }
        : record,
    )
    await expect(overlaysOf(doc)).rejects.toThrow(GraphOverlayError)
    await expect(overlaysOf(doc)).rejects.toMatchObject({ rule: 'O3' })
  })

  it('refuses a chunk after a scoped overlay by the spec’s block rule', async () => {
    const doc = [
      ...atlas(),
      {
        is: 'note',
        name: 'atlas.closed',
        scope: [],
        subjects: 2,
        at: [1],
        entries: [true],
      },
      { is: 'note', name: 'atlas.body', value: 1 },
    ]
    await expect(overlaysOf(doc)).rejects.toMatchObject({ rule: 'A7' })
  })
})
