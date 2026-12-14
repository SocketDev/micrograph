import { describe, expect, it } from 'vitest'

import atlasJson from '../helpers/test-atlas-spec.json' with { type: 'json' }
import { FACTS_SBOM_KINDS, FACTS_SBOM_SPEC } from '../../src/format/document.js'
import { GraphBuilder, graphBuilderSpec } from '../../src/graph/graph-builder.js'
import { compileGraphSpec } from '../../src/graph/graph-spec.js'
import { validateGraph } from '../../src/graph/graph-validate.js'
import { GraphRecordError } from '../../src/graph/graph-errors.js'
import { engine } from '../../src/engine/engine.js'
import { factsSBOMNodeInputOf } from '../../src/format/facts-sbom.generated.js'
import { FactsSBOMStore } from '../../src/store/store.js'
import { ATLAS_KIND_NAMES, atlasNodeInputOf } from '../helpers/test-atlas.generated.js'
import { laidOut } from '../helpers/test-record-list.js'
import { ATLAS_PLACES } from '../helpers/test-atlas-docs.js'

import type { FactsSBOMKind } from '../../src/format/document.js'
import type { GraphBuilderInput, GraphBuilderSpec } from '../../src/graph/graph-builder.js'
import type { GraphSpec } from '../../src/graph/graph-spec.js'
import type { FactsSBOMNodeInput } from '../../src/format/facts-sbom.generated.js'
import type { AtlasKind, AtlasNodeInput } from '../helpers/test-atlas.generated.js'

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

// A write starts once the writes queued before it settle, a microtask on.
function started(): Promise<void> {
  return Promise.resolve()
}

function builder(spec: GraphSpec = ATLAS): AtlasBuilder {
  return new GraphBuilder({ ...ATLAS_BUILDER, spec }, node => node)
}

function loadedBuilder(doc: string, spec: GraphSpec = ATLAS) {
  return GraphBuilder.loaded({ ...ATLAS_BUILDER, spec }, (node: AtlasNodeInput<string>) => node, doc)
}

type Doc = { [member: string]: unknown }

async function documentOf(store: AtlasBuilder): Promise<Doc> {
  return JSON.parse(await store.text())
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
    const written = await store.text()
    const doc: Doc = JSON.parse(written)
    expect(Object.keys(doc)).toEqual(['spec', 'version', 'p', 's', 'r', 'e', 'm'])
    expect(doc['p']).toEqual([{ c: 'A' }, { c: 'B' }, { c: 'C' }])
    expect(await validateGraph(ATLAS, written)).toEqual([])
    const { store: loaded, numbering } = await loadedBuilder(written)
    expect(numbering.table('map')).toHaveLength(1)
    expect(await loaded.text()).toEqual(await store.text())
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
    expect(await leftFirst.text()).toEqual(await rightFirst.text())
    const doubled = builder()
    await doubled.addStore(left)
    await doubled.addStore(left)
    expect(await doubled.text()).toEqual(await left.text())
  })

  it('keeps what each root kind reaches, writing and composing', async () => {
    const codes = async (store: AtlasBuilder) => (await documentOf(store))['p']
    for (const [store, kept] of [
      [builder(), [{ c: 'A' }, { c: 'B' }]],
      [builder(ATLAS_PLACES), [{ c: 'A' }, { c: 'B' }, { c: 'Z' }]],
    ] as const) {
      await addMap(store, 't', ['A', 'B'])
      store.add({ of: 'place', code: 'Z' })
      expect(await codes(store)).toEqual(kept)
    }
    const lone = builder(ATLAS_PLACES)
    lone.add({ of: 'place', code: 'Z' })
    const composed = builder(ATLAS_PLACES)
    await composed.addStore(lone)
    expect(await codes(composed)).toEqual([{ c: 'Z' }])
    expect(await validateGraph(ATLAS_PLACES, await composed.text())).toEqual([])
  })

  it('numbers children first from the paths of each root kind', async () => {
    const numbered = (roots: string[], paths: string[][]) => {
      const spec = compileGraphSpec({
        ...atlasJson,
        roots,
        numbering: { rule: 'A13', kind: 'stop', step: 'next', roots: paths },
      })
      const store = builder(spec)
      const [a, b] = [store.add({ of: 'place', code: 'A' }), store.add({ of: 'place', code: 'B' })]
      const last = store.add({ of: 'stop', place: b })
      store.add({ of: 'route', label: 'lone', starts: [store.add({ of: 'stop', place: a, next: [last] })] })
      return { spec, store }
    }
    const cases: [string[], string[][]][] = [
      [['route', 'map'], [['starts'], ['regions', 'routes', 'starts']]],
      [['stop', 'route'], []],
    ]
    for (const [roots, paths] of cases) {
      const { spec, store } = numbered(roots, paths)
      const written = await store.text()
      expect(JSON.parse(written)['s']).toEqual([{ p: 1 }, { n: [0], p: 0 }])
      expect(await validateGraph(spec, written)).toEqual([])
    }
    await expect(numbered(['route', 'map'], [['regions', 'routes', 'starts']]).store.text()).rejects.toThrow(
      "is reached from none of the numbering's roots",
    )
  })

  it("refuses by the spec's own rule names", async () => {
    await expect(
      loadedBuilder(JSON.stringify({ spec: 'facts-sbom', version: 1 })),
    ).rejects.toMatchObject({ rule: 'A0' })
    const store = builder()
    await addMap(store, 't', ['A'])
    const doc = await documentOf(store)
    await expect(loadedBuilder(JSON.stringify(repeated(doc, 'p', 0)))).rejects.toThrow(
      GraphRecordError,
    )
  })

  it('stores an input whose conversion adds another node', () => {
    const store: GraphBuilder<string, GraphBuilderInput, GraphBuilderInput> = new GraphBuilder(
      graphBuilderSpec(ATLAS),
      (node: GraphBuilderInput) =>
        node.of === 'stop' && node.region === undefined ? { ...node, region: store.add({ of: 'region', name: 'R' }) } : node,
    )
    const stop = store.add({ of: 'stop' })
    expect(store.readStored(stop)).toEqual({ of: 'stop', region: stop - 1 })
  })

  it('takes the form its members choose, refusing an input no form fits', async () => {
    const store = new GraphBuilder(graphBuilderSpec(ATLAS), (node: GraphBuilderInput) => node)
    const place = store.add({ of: 'place', code: 'P' })
    const region = store.add({ of: 'region', name: 'R' })
    for (const stop of [{ of: 'stop', region }, { of: 'stop', place, unmapped: true }]) {
      expect(store.readStored(store.add(stop))).toEqual(stop)
    }
    const noForm = `${ATLAS.rules.form}: stop names exactly one of place and region`
    expect(() => store.add({ of: 'stop', place, region })).toThrow(GraphRecordError)
    expect(() => store.add({ of: 'stop', place, region })).toThrow(noForm)
    for (const unmapped of ['yes', 1, [place]]) {
      expect(() => store.add({ of: 'stop', place, unmapped })).toThrow(
        `${ATLAS.rules.form}: stop has unmapped other than true`,
      )
    }
    const refusals: readonly [GraphBuilderInput, string][] = [
      [{ of: 'stop', place: 'P' }, 'stop has no place'],
      [{ of: 'stop', place: true }, 'stop has no place'],
      [{ of: 'stop', place: [place, 0.5] }, 'stop has no place'],
      [{ of: 'place', code: 5 }, 'place has no code'],
    ]
    for (const [input, refused] of refusals) {
      expect(() => store.add(input)).toThrow(GraphRecordError)
      expect(() => store.add(input)).toThrow(`${ATLAS.rules.member}: ${refused}`)
    }
    const size = store.size
    const batch = store.batch()
    batch.add({ of: 'stop', place })
    batch.add({ of: 'stop', place, region })
    await expect(batch.commit()).rejects.toMatchObject({
      rule: ATLAS.rules.form,
      message: `${ATLAS.rules.form}: stop input 1 names exactly one of place and region`,
    })
    expect(store.size).toBe(size)
  })

  it('numbers a store a refused commit left as it was', async () => {
    const store = builder()
    store.add({ of: 'place', code: 'P' })
    const before = await store.text()
    const batch = store.batch()
    const region = batch.add({ of: 'region', name: 'R' })
    batch.add({ of: 'map', title: 'M', regions: [region] })
    batch.add({ of: 'map', title: 'N', regions: [] })
    const committing = batch.commit()
    await started()
    const numbered = store.text()
    await expect(committing).rejects.toMatchObject({ rule: 'A10' })
    expect(await numbered).toEqual(before)
  })

  it('takes no other write while it commits, but runs one queued after', async () => {
    const store = builder()
    const batch = store.batch()
    batch.add({ of: 'place', code: 'A' })
    let queued: Promise<number> | undefined
    await batch.commit(() => {
      expect(() => store.add({ of: 'place', code: 'Z' })).toThrow(
        'A store committing a batch takes no other writes',
      )
      queued = store.serially(() => Promise.resolve(store.add({ of: 'place', code: 'Z' })))
    })
    expect(await queued).toBe(1)
  })

  it('drops what a commit added when the write within it throws', async () => {
    const store = builder()
    store.add({ of: 'place', code: 'A' })
    const batch = store.batch()
    batch.add({ of: 'place', code: 'B' })
    await expect(
      batch.commit(() => {
        throw new Error('refused within')
      }),
    ).rejects.toThrow('refused within')
    expect(store.size).toBe(1)
    expect(store.add({ of: 'place', code: 'C' })).toBe(1)
    expect(store.identity(1, 'code')).toBe('C')
  })

  it('passes on what the write within a commit throws as it is', async () => {
    class HostError extends Error {}
    const thrown = new HostError('record:W1\nfrom the host')
    const batch = builder().batch()
    batch.add({ of: 'place', code: 'B' })
    await expect(
      batch.commit(() => {
        throw thrown
      }),
    ).rejects.toBe(thrown)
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
    await expect(loadedBuilder(JSON.stringify(doc('b')), named)).rejects.toMatchObject({
      rule: 'A14',
    })
    await expect(loadedBuilder(JSON.stringify(doc('c')), named)).resolves.toBeDefined()
  })

  it('takes no store of another spec', async () => {
    const foreign = new GraphBuilder<
      FactsSBOMKind,
      never,
      FactsSBOMNodeInput<string>
    >(
      {
        spec: ATLAS,
        kinds: FACTS_SBOM_KINDS,
        inputOf: factsSBOMNodeInputOf,
        refuse: (rule, message) => new GraphRecordError(rule, message),
      },
      node => node,
    )
    const factsSBOM = new FactsSBOMStore((id: string) => id)
    expect(factsSBOM.spec).toBe(FACTS_SBOM_SPEC)
    await expect(factsSBOM.addStore(foreign)).rejects.toThrow(
      'A store of atlas adds to no store of facts-sbom',
    )
  })
})

describe('a document\'s bytes', () => {
  it('are read as given, though the host detaches and overwrites them mid-load', async () => {
    const store = builder()
    await addMap(store, 't', Array.from({ length: 20_000 }, (_, at) => `P${at}`))
    const written = new TextEncoder().encode(await store.text())
    const native = engine()
    for (const read of [
      (into: InstanceType<typeof native.NativeStore>, bytes: Uint8Array) => into.load(bytes),
      (into: InstanceType<typeof native.NativeStore>, bytes: Uint8Array) => into.addDocument(bytes, false),
    ]) {
      const into = new native.NativeStore(ATLAS.native)
      const buffer = new ArrayBuffer(written.length)
      const bytes = new Uint8Array(buffer)
      bytes.set(written)
      const reading = read(into, bytes)
      new Uint8Array(buffer.transfer()).fill(0x20)
      await reading
      expect(into.size).toBe(store.size)
    }
  })
})

describe('a store\'s text', () => {
  it('is written by a numbering of that store alone', async () => {
    const native = engine()
    const spec = FACTS_SBOM_SPEC.native
    const [own, other] = [new native.NativeStore(spec), new native.NativeStore(spec)]
    const numbering = await own.numbering(0)
    expect(() => other.text(numbering)).toThrow("The numbering numbers another store's nodes")
    expect(await own.text(numbering).next(64)).toBe('{"spec":"facts-sbom","version":1}')
  })
})
