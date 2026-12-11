import { describe, expect, it } from 'vitest'

import atlasJson from '../testing/test-atlas-spec.json' with { type: 'json' }
import { MICRO_SBOM_KINDS, MICRO_SBOM_SPEC } from '../format/document.js'
import { GraphBuilder } from './graph-builder.js'
import { compileGraphSpec } from './graph-spec.js'
import { GraphRecordError, validateGraph } from './graph-validate.js'
import { microSBOMNodeInputOf } from '../format/micro-sbom.generated.js'
import { MicroSBOMStore } from '../store/store.js'
import { setYieldHook } from '../util/yield.js'
import { ATLAS_KIND_NAMES, atlasNodeInputOf } from '../testing/test-atlas.generated.js'
import { laidOut } from '../testing/test-record-list.js'

import type { MicroSBOMKind } from '../format/document.js'
import type { GraphBuilderSpec } from './graph-builder.js'
import type { MicroSBOMNodeInput } from '../format/micro-sbom.generated.js'
import type { AtlasKind, AtlasNodeInput } from '../testing/test-atlas.generated.js'

const ATLAS = compileGraphSpec(atlasJson)

const ATLAS_BUILDER: GraphBuilderSpec<AtlasKind, AtlasNodeInput<string>> = {
  spec: ATLAS,
  kinds: ATLAS_KIND_NAMES,
  inputOf: atlasNodeInputOf,
  refuse: (rule, message) => new GraphRecordError(rule, message),
}

type AtlasBuilder = GraphBuilder<
  AtlasKind,
  AtlasNodeInput<string>,
  AtlasNodeInput<string>
>

function builder(): AtlasBuilder {
  return new GraphBuilder(ATLAS_BUILDER, node => node)
}

async function textOf(store: AtlasBuilder): Promise<string[]> {
  const texts: string[] = []
  for await (const { block, text } of store.records()) {
    texts.push(`${block} ${text}`)
  }
  return texts
}

type Doc = { [member: string]: unknown }

async function documentOf(store: AtlasBuilder): Promise<Doc> {
  let text = ''
  for await (const chunk of store.chunks()) {
    text += chunk
  }
  return JSON.parse(text)
}

// `doc` with a block's record at `at` written again at the block's end.
function repeated(doc: Doc, key: string, at: number): Doc {
  const block = doc[key]
  if (!Array.isArray(block)) {
    throw new Error(`No block ${key}`)
  }
  return { ...doc, [key]: [...block, block.at(at)] }
}

// A map whose regions share one route, the route's stops a cycle.
async function addMap(
  store: AtlasBuilder,
  title: string,
  places: string[],
): Promise<number> {
  const ats = places.map(code => store.add({ of: 'place', code }))
  const batch = store.batch()
  const stops = ats.map(() => batch.reserve())
  for (const [at, stop] of stops.entries()) {
    batch.define(stop, {
      of: 'stop',
      place: ats[at] ?? 0,
      next: [stops[(at + 1) % stops.length] ?? 0],
    })
  }
  const resolve = await batch.commit()
  const route = store.add({
    of: 'route',
    label: 'loop',
    starts: [resolve(stops[0] ?? 0)],
  })
  const north = store.add({ of: 'region', name: 'north', routes: [route] })
  const south = store.add({ of: 'region', name: 'south', routes: [route] })
  return store.add({ of: 'map', title, regions: [north, south] })
}

describe('a builder over another spec', () => {
  it('writes a document its spec accepts, and reads it back', async () => {
    const store = builder()
    await addMap(store, 't', ['A', 'B', 'C'])
    const doc = await documentOf(store)
    expect(Object.keys(doc)).toEqual(['spec', 'version', 'p', 's', 'r', 'e', 'm'])
    expect(doc['p']).toEqual([{ c: 'A' }, { c: 'B' }, { c: 'C' }])
    expect(await validateGraph(ATLAS, doc)).toEqual([])
    const loaded = builder()
    const numbering = await loaded.loadWritten(doc)
    expect(numbering.table('map')).toHaveLength(1)
    expect(await textOf(loaded)).toEqual(await textOf(store))
  })

  it('merges alike nodes and alike cycles', async () => {
    const store = builder()
    expect(store.add({ of: 'place', code: 'A' })).toBe(
      store.add({ of: 'place', code: 'A' }),
    )
    const first = await addMap(store, 't', ['A', 'B'])
    const size = store.size
    expect(await addMap(store, 't', ['A', 'B'])).toBe(first)
    expect(store.size).toBe(size)
  })

  it('composes by union, in any order', async () => {
    const left = builder()
    await addMap(left, 'one', ['A', 'B'])
    const right = builder()
    await addMap(right, 'two', ['B', 'C', 'D'])
    const leftFirst = builder()
    await leftFirst.addStore(left)
    await leftFirst.addStore(right)
    const rightFirst = builder()
    await rightFirst.addStore(right)
    await rightFirst.addStore(left)
    expect(await textOf(leftFirst)).toEqual(await textOf(rightFirst))
    const doubled = builder()
    await doubled.addStore(left)
    await doubled.addStore(left)
    expect(await textOf(doubled)).toEqual(await textOf(left))
  })

  it("refuses by the spec's own rule names", async () => {
    await expect(
      builder().loadWritten({ spec: 'micro-sbom', version: 1 }),
    ).rejects.toMatchObject({ rule: 'A0' })
    const store = builder()
    await addMap(store, 't', ['A'])
    const doc = await documentOf(store)
    await expect(builder().loadWritten(repeated(doc, 'p', 0))).rejects.toThrow(
      GraphRecordError,
    )
  })

  it('leaves the store as it was when a load fails', async () => {
    const source = builder()
    await addMap(source, 't', ['A', 'B'])
    const doc = await documentOf(source)
    const store = builder()
    await expect(store.loadWritten(repeated(doc, 'm', -1))).rejects.toThrow(
      /repeats/,
    )
    expect(store.size).toBe(0)
    expect(store.resets).toBe(1)
    await store.loadWritten(doc)
    expect(await textOf(store)).toEqual(await textOf(source))
  })

  it('takes no other write while it loads', async () => {
    const source = builder()
    await addMap(source, 't', ['A'])
    const doc = await documentOf(source)
    const store = builder()
    let resume = () => {}
    const paused = new Promise<void>(resolve => {
      resume = resolve
    })
    let reached = () => {}
    const yielded = new Promise<void>(resolve => {
      reached = resolve
    })
    setYieldHook({
      shouldYield: () => true,
      yield: () => {
        reached()
        return paused
      },
    })
    try {
      const loading = store.loadWritten(doc)
      await yielded
      expect(() => store.add({ of: 'place', code: 'Z' })).toThrow(
        'A store loading a document takes no other writes',
      )
      setYieldHook({ shouldYield: () => false, yield: () => Promise.resolve() })
      resume()
      await loading
    } finally {
      setYieldHook({ shouldYield: () => false, yield: () => Promise.resolve() })
    }
    expect(await textOf(store)).toEqual(await textOf(source))
  })

  it('numbers a store a refused commit left as it was', async () => {
    const store = builder()
    store.add({ of: 'place', code: 'P' })
    const before = await textOf(store)
    let resume = () => {}
    const paused = new Promise<void>(resolve => {
      resume = resolve
    })
    let reached = () => {}
    const yielded = new Promise<void>(resolve => {
      reached = resolve
    })
    setYieldHook({
      shouldYield: () => true,
      yield: () => {
        if (store.size < 3) {
          return Promise.resolve()
        }
        reached()
        return paused
      },
    })
    try {
      const batch = store.batch()
      const region = batch.add({ of: 'region', name: 'R' })
      batch.add({ of: 'map', title: 'M', regions: [region] })
      batch.add({ of: 'map', title: 'N', regions: [] })
      const committing = batch.commit()
      await yielded
      const numbered = textOf(store)
      setYieldHook({ shouldYield: () => false, yield: () => Promise.resolve() })
      resume()
      await expect(committing).rejects.toMatchObject({ rule: 'A10' })
      expect(store.resets).toBe(1)
      expect(await numbered).toEqual(before)
    } finally {
      setYieldHook({ shouldYield: () => false, yield: () => Promise.resolve() })
    }
  })

  it('takes no other write while it commits, but runs one queued after', async () => {
    const store = builder()
    let resume = () => {}
    const paused = new Promise<void>(resolve => {
      resume = resolve
    })
    let reached = () => {}
    const yielded = new Promise<void>(resolve => {
      reached = resolve
    })
    setYieldHook({
      shouldYield: () => true,
      yield: () => {
        reached()
        return paused
      },
    })
    try {
      const batch = store.batch()
      batch.add({ of: 'place', code: 'A' })
      const committing = batch.commit()
      await yielded
      expect(() => store.add({ of: 'place', code: 'Z' })).toThrow(
        'A store committing a batch takes no other writes',
      )
      const queued = store.serially(() =>
        Promise.resolve(store.add({ of: 'place', code: 'Z' })),
      )
      setYieldHook({ shouldYield: () => false, yield: () => Promise.resolve() })
      resume()
      await committing
      expect(await queued).toBe(1)
    } finally {
      setYieldHook({ shouldYield: () => false, yield: () => Promise.resolve() })
    }
  })

  it('checks rules on later records once they are loaded', async () => {
    const named = compileGraphSpec({
      ...atlasJson,
      kinds: atlasJson.kinds.map(kind =>
        kind.name === 'stop'
          ? {
              ...kind,
              identity: [
                ...kind.identity,
                { name: 'name', type: 'string', optional: true },
              ],
              keys: { ...kind.keys, name: 'a' },
            }
          : kind,
      ),
      nodeRules: [
        ...atlasJson.nodeRules,
        {
          rule: 'A14',
          check: 'distinctBy',
          kind: 'stop',
          slot: 'next',
          field: 'name',
          detail: 'two next stops share a name',
        },
      ],
    })
    // Stop 0 runs to the later stops 1 and 2, which run back to it.
    const doc = (second: string) =>
      laidOut(named, [
        { type: 'place', code: 'A' },
        { type: 'place', code: 'B' },
        { type: 'place', code: 'C' },
        { type: 'stop', place: 0, name: 'a', next: [4, 5] },
        { type: 'stop', place: 1, name: 'b', next: [3] },
        { type: 'stop', place: 2, name: second, next: [3] },
        { type: 'route', label: 'main', starts: [3] },
        { type: 'region', name: 'north', routes: [6] },
        { type: 'map', title: 't', regions: [7] },
      ])
    const store = new GraphBuilder(
      { ...ATLAS_BUILDER, spec: named },
      (node: AtlasNodeInput<string>) => node,
    )

    await expect(store.loadWritten(doc('b'))).rejects.toMatchObject({
      rule: 'A14',
    })
    await expect(store.loadWritten(doc('c'))).resolves.toBeDefined()
  })

  it('takes no store of another spec', async () => {
    const foreign = new GraphBuilder<
      MicroSBOMKind,
      never,
      MicroSBOMNodeInput<string>
    >(
      {
        spec: ATLAS,
        kinds: MICRO_SBOM_KINDS,
        inputOf: microSBOMNodeInputOf,
        refuse: (rule, message) => new GraphRecordError(rule, message),
      },
      node => node,
    )
    const microSBOM = new MicroSBOMStore((id: string) => id)
    expect(microSBOM.spec).toBe(MICRO_SBOM_SPEC)
    await expect(microSBOM.addStore(foreign)).rejects.toThrow(
      'A store of atlas adds to no store of micro-sbom',
    )
  })
})
