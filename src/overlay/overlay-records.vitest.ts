import { createHash } from 'node:crypto'

import { describe, expect, it } from 'vitest'

import { canonicalJson } from '../util/canonical-json.js'
import { xxh32 } from '../util/xxh32.js'
import { isObject } from '../format/document.js'
import {
  MICRO_SBOM_OVERLAYS,
  defineGraphOverlayRegistry,
} from './overlay-registry.js'
import {
  GRAPH_ITEM_FLOOR,
  GRAPH_MAX_VALUE_DEPTH,
  GraphRecordPool,
  GraphRecordReader,
  GraphRecordRef,
  graphChunkSpot,
  graphDigest,
  graphItemBudget,
  graphRecordPosition,
} from './overlay-records.js'
import { GraphBudgetError } from './subject-index.js'
import { GraphOverlayError } from './overlay-forms.js'
import { MicroSBOMOverlays, composeMicroSBOMOverlays } from './overlay.js'
import { validateMicroSBOM } from '../format/validate.js'
import { app, dep, identity, newStore, pkg } from '../testing/test-utils.js'
import { declaredIn } from '../testing/test-declarations.js'

import type { GraphValueType } from '../graph/graph-spec.js'
import type { GraphOverlayRegistry } from './overlay-registry.js'
import type { MicroSBOMOverlayValues } from './overlay-registry.js'
import type { MicroSBOM } from '../format/document.js'

type Link = { url: string }
type Advisory = {
  id: string
  aliases?: readonly string[]
  links?: readonly Link[]
}

const LINK: GraphValueType = {
  type: 'shared',
  name: 'example.link',
  value: {
    type: 'object',
    properties: new Map([['url', { type: 'string' }]]),
    required: ['url'],
  },
}
const ADVISORY_VALUE: GraphValueType = {
  type: 'object',
  properties: new Map<string, GraphValueType>([
    ['id', { type: 'string' }],
    ['aliases', { type: 'list', items: { type: 'string' } }],
    ['links', { type: 'list', items: LINK }],
  ]),
  required: ['id'],
}
const ADVISORY: GraphValueType = {
  type: 'shared',
  name: 'example.advisory',
  value: ADVISORY_VALUE,
}

const isLink = (value: unknown): value is Link =>
  isObject(value) && typeof value['url'] === 'string'
const isAdvisory = (value: unknown): value is Advisory =>
  isObject(value) && typeof value['id'] === 'string'
const isNaturals = (value: unknown): value is readonly number[] =>
  Array.isArray(value) &&
  value.every(item => Number.isInteger(item) && item >= 0)
const isNatural = (value: unknown): value is number =>
  Number.isInteger(value) && typeof value === 'number' && value >= 0

type Values = MicroSBOMOverlayValues & {
  'example.link': Link
  'example.advisory': Advisory
  'example.affects': Advisory
  'example.lines': readonly number[]
  'example.rank': number
}

const REGISTRY: GraphOverlayRegistry<Values> = defineGraphOverlayRegistry({
  ...MICRO_SBOM_OVERLAYS,
  'example.link': { shared: true, value: LINK.value, isValue: isLink },
  'example.advisory': { shared: true, value: ADVISORY_VALUE, isValue: isAdvisory },
  'example.affects': {
    subject: 'package',
    repeatable: true,
    value: ADVISORY,
    isValue: isAdvisory,
  },
  'example.lines': {
    subject: 'package',
    repeatable: false,
    value: { type: 'list', items: { type: 'natural' } },
    isValue: isNaturals,
  },
  'example.rank': {
    subject: 'package',
    repeatable: false,
    value: { type: 'natural' },
    isValue: isNatural,
  },
})

const PACKAGES = 40
// Sixteen digits, so each element is 16 bytes and ends a leaf with odds 16 / 4096.
const long = (k: number) => 10 ** 15 + k
const cutting = (n: number) => xxh32(String(n)) < 16 * 2 ** 20
const longs = Array.from({ length: 4000 }, (_, k) => long(k))
const kept = longs.filter(n => !cutting(n))
const cut = longs.filter(cutting)

function advisory(at: number): Advisory {
  return {
    id: `EX-${at}`,
    aliases: Array.from({ length: at % 3 ? 20 : 300 }, (_, k) => `A-${at}-${k}`.padEnd(60, '-')),
    links: Array.from({ length: 10 }, (_, k) => ({
      url: `https://example.com/${(at + k) % 7}`,
    })),
  }
}

async function written(
  reversed = false,
): Promise<MicroSBOMOverlays<string, Values>> {
  const store = newStore()
  const packages = Array.from({ length: PACKAGES }, (_, at) =>
    store.add(pkg(`pkg:npm/p${String(at).padStart(2, '0')}@1`)),
  )
  app(
    store,
    packages.map(at => store.add(dep(at))),
  )
  const overlays = new MicroSBOMOverlays(store, REGISTRY)
  const order = reversed ? packages.toReversed() : packages
  for (const [at, node] of order.entries()) {
    const index = reversed ? PACKAGES - 1 - at : at
    overlays.set('example.rank', [node], index % 5)
    overlays.set(
      'example.lines',
      [node],
      Array.from({ length: index % 4 ? 3 : 1000 + index }, (_, k) => long(k * index)),
    )
    const advisories = Array.from({ length: index % 2 ? 20 : 1 }, (_, k) =>
      advisory(index + k),
    )
    for (const each of reversed ? advisories.toReversed() : advisories) {
      overlays.set('example.affects', [node], each)
    }
  }
  return overlays
}

const text = (doc: readonly unknown[]) => canonicalJson(doc)

function namesOf(doc: readonly unknown[]): string[] {
  return doc.flatMap(record =>
    isObject(record) && typeof record['name'] === 'string'
      ? [record['name']]
      : [],
  )
}

async function rules(doc: readonly unknown[]): Promise<string[]> {
  return (await validateMicroSBOM(doc, REGISTRY)).map(({ rule }) => rule)
}

describe('Chunked and shared values', () => {
  it('writes long lists as chunk trees and values as item spaces, and reads them back', async () => {
    const overlays = await written()
    const doc = await overlays.document()
    const names = new Set(namesOf(doc))
    for (const name of [
      'example.advisory/id',
      'example.advisory/aliases',
      'example.advisory/aliases/',
      'example.advisory/links',
      'example.link/url',
      'example.advisory/aliases/value/chunk',
      'example.advisory/aliases//entries/chunk',
      'example.affects/entries/chunk',
      'example.lines//entries/chunk',
      'example.lines/value/chunk',
      'example.lines/value/chunks',
    ]) {
      expect(names).toContain(name)
    }
    expect(await rules(doc)).toEqual([])
    const read = await MicroSBOMOverlays.load(doc, identity, REGISTRY)
    for (const name of ['example.affects', 'example.lines', 'example.rank'] as const) {
      expect([...read.subjects(name)].length).toBe(PACKAGES)
    }
    const numbering = await overlays.store.numbering()
    const readNumbering = await read.store.numbering()
    for (const node of numbering.table('package')) {
      const at = readNumbering.node(numbering.position(node))
      expect(read.all('example.affects', [at])).toEqual(
        overlays.all('example.affects', [node]),
      )
      expect(read.get('example.lines', [at])).toEqual(
        overlays.get('example.lines', [node]),
      )
      expect(read.get('example.rank', [at])).toEqual(
        overlays.get('example.rank', [node]),
      )
    }
    expect(text(await read.document())).toBe(text(doc))
  })

  it('writes the same bytes whatever order values are set in, and composed with itself', async () => {
    const doc = await (await written()).document()
    expect(text(await (await written(true)).document())).toBe(text(doc))
    const composed = await composeMicroSBOMOverlays(
      REGISTRY,
      identity,
      await MicroSBOMOverlays.load(doc, identity, REGISTRY),
      await MicroSBOMOverlays.load(doc, identity, REGISTRY),
    )
    expect(text(await composed.document())).toBe(text(doc))
  })

  it('writes a column over 1 KiB as a chunk tree', async () => {
    const store = newStore()
    const packages = Array.from({ length: 400 }, (_, at) => store.add(pkg(`pkg:npm/r${at}@1`)))
    app(
      store,
      packages.map(at => store.add(dep(at))),
    )
    const overlays = new MicroSBOMOverlays(store, REGISTRY)
    for (const [at, node] of packages.entries()) {
      overlays.set('example.rank', [node], at % 5)
    }
    const doc = await overlays.document()
    expect(namesOf(doc)).toContain('example.rank/column/chunk')
    expect(await rules(doc)).toEqual([])
    const read = await MicroSBOMOverlays.load(doc, identity, REGISTRY)
    expect(text(await read.document())).toBe(text(doc))
  })

  it('chunks a value read from a document as it chunks the same value set fresh', async () => {
    const store = newStore()
    const [one = -1, two = -1] = [store.add(pkg('pkg:npm/a@1')), store.add(pkg('pkg:npm/b@1'))]
    app(store, [store.add(dep(one)), store.add(dep(two))])
    const value = longs.slice(0, 3000)
    const both = new MicroSBOMOverlays(store, REGISTRY)
    both.set('example.lines', [one], value)
    both.set('example.lines', [two], [...value])
    const expected = text(await both.document())
    expect(namesOf(await both.document())).toContain('example.lines/value/chunks')
    const alone = (node: number) => {
      const overlays = new MicroSBOMOverlays(store, REGISTRY)
      overlays.set('example.lines', [node], value)
      return overlays.document()
    }
    const first = await alone(one)
    const read = await MicroSBOMOverlays.load(first, identity, REGISTRY)
    const numbering = await store.numbering()
    read.set('example.lines', [(await read.store.numbering()).node(numbering.position(two))], [...value])
    expect(text(await read.document())).toBe(expected)
    const composed = await composeMicroSBOMOverlays(
      REGISTRY,
      identity,
      await MicroSBOMOverlays.load(first, identity, REGISTRY),
      await MicroSBOMOverlays.load(await alone(two), identity, REGISTRY),
    )
    expect(text(await composed.document())).toBe(expected)
  })
})

// One package whose lines are the first n longs, its items: the record
// `example.lines` and its space's `example.lines/`, after `base`.
async function lines(n: number): Promise<{ doc: MicroSBOM; base: number }> {
  const store = newStore()
  app(store, [store.add(dep(store.add(pkg('pkg:npm/p@1'))))])
  const overlays = new MicroSBOMOverlays(store, REGISTRY)
  const [node = -1] = (await store.numbering()).table('package')
  overlays.set(
    'example.lines',
    [node],
    Array.from({ length: n }, (_, at) => long(at)),
  )
  const doc: MicroSBOM = await overlays.document()
  const base = doc.findIndex(
    record => record.type === 'overlay' && record.name.startsWith('example.lines'),
  )
  return { doc, base }
}

// `doc` with `chunks` for its own, and the `entries` of its record or its space replaced.
function withChunks(
  { doc, base }: { doc: MicroSBOM; base: number },
  chunks: readonly unknown[],
  { entries, space }: { entries?: unknown; space?: unknown },
): unknown[] {
  const named = (name: string) =>
    doc.find(record => record.type === 'overlay' && record.name === name)
  const scoped = named('example.lines')
  const items = named('example.lines/')
  return declaredIn(REGISTRY, [
    ...doc.slice(0, base),
    ...chunks,
    entries === undefined ? scoped : { ...scoped, entries },
    space === undefined ? items : { ...items, entries: space },
  ])
}

const leaf = (value: unknown, name = 'example.lines/value/chunk') => ({
  type: 'overlay',
  name,
  value,
})
const spaceLeaf = (value: unknown) => leaf(value, 'example.lines//entries/chunk')

describe('Reading a document again', () => {
  it('reads it as it is now, though changed in place since', async () => {
    const doc: unknown[] = JSON.parse(JSON.stringify(await (await written()).document()))
    const leaves = doc.flatMap((record): unknown[][] =>
      isObject(record) && record['name'] === 'example.lines/value/chunk' && Array.isArray(record['value'])
        ? [record['value']]
        : [],
    )
    const [first, second] = leaves
    expect(await rules(doc)).toEqual([])
    if (first && second) {
      second.splice(0, second.length, ...first)
    }
    expect(await rules(doc)).toContain('W8')
  })
})

describe('Refusing lists not chunked as §8 says', () => {
  const upTo = (n: number) => Array.from({ length: n }, (_, at) => long(at))
  // Seventy elements that cut nowhere, then one that cuts: one leaf over 1 KiB,
  // whose digest cuts nowhere either.
  const runs = cut
    .map((upper, at) => [...kept.filter(n => n > (cut[at - 1] ?? 0) && n < upper).slice(-70), upper])
    .filter(run => run.length === 71 && graphDigest(run).readUInt32BE(0) >= 2 ** 28)
  const run = (at: number) => runs[at] ?? []
  const chunks = (base: number, ...children: number[]) => ({
    type: 'overlay',
    name: 'example.lines//entries/chunks',
    value: children.map(child => base + child),
  })

  it('accepts the chunks a writer writes', async () => {
    for (const n of [3, 9, 64, 65, 100, 2000]) {
      const { doc } = await lines(n)
      expect(await rules(doc)).toEqual([])
      expect(namesOf(doc).includes('example.lines//entries/chunk')).toBe(n > 64)
    }
  })

  it('refuses a list over 1 KiB in place', async () => {
    expect(await rules(withChunks(await lines(65), [], { space: upTo(65) }))).toEqual(['O4'])
  })

  it('refuses a short list as a chunk root', async () => {
    const written = await lines(3)
    expect(
      await rules(withChunks(written, [spaceLeaf(upTo(3))], { space: written.base })),
    ).toEqual(['O4'])
  })

  it('refuses a list of 1 KiB or less as a chunk root', async () => {
    const written = await lines(64)
    expect(
      await rules(withChunks(written, [spaceLeaf(upTo(64))], { space: written.base })),
    ).toEqual(['O4'])
  })

  it('refuses a tree cut elsewhere than §8 cuts it', async () => {
    const across = [...run(0), ...run(1).slice(0, 10)]
    const written = await lines(across.length)
    expect(
      await rules(withChunks(written, [spaceLeaf(across)], { space: written.base })),
    ).toEqual(['O4'])
  })

  describe('each chunk where it is read', () => {
    async function read(runs: number, at: (base: number) => unknown[], root: number) {
      const space = Array.from({ length: runs }, (_, k) => run(k)).flat()
      const written = await lines(space.length)
      const { base } = written
      return rules(withChunks(written, at(base), { space: base + root }))
    }

    it('accepts two chunks cut as §8 cuts them', async () => {
      expect(
        await read(2, base => [spaceLeaf(run(0)), spaceLeaf(run(1)), chunks(base, 0, 1)], 2),
      ).toEqual([])
    })

    it('refuses a chunk ending before a cut, though its level ends at one', async () => {
      const [first, second] = [run(0).slice(0, 4), run(0).slice(4)]
      expect(
        await read(2, base => [spaceLeaf(first), spaceLeaf(second), spaceLeaf(run(1)), chunks(base, 0, 1, 2)], 3),
      ).toEqual(['O4'])
    })

    it('refuses a root over one chunk', async () => {
      expect(await read(1, base => [spaceLeaf(run(0)), chunks(base, 0)], 1)).toEqual(['O4'])
    })

    it('refuses a chunk of chunks ending before a cut', async () => {
      // The lower chunk of chunks ends at the first chunk, whose digest cuts nowhere.
      expect(
        await read(
          2,
          base => [spaceLeaf(run(0)), spaceLeaf(run(1)), chunks(base, 0), chunks(base, 1), chunks(base, 2, 3)],
          4,
        ),
      ).toEqual(['O4'])
    })

    it('refuses chunks of unequal heights under one root', async () => {
      expect(
        await read(
          3,
          base => [spaceLeaf(run(0)), spaceLeaf(run(1)), spaceLeaf(run(2)), chunks(base, 1, 2), chunks(base, 0, 3)],
          4,
        ),
      ).toEqual(['O4'])
    })

    it('refuses a chunk after the record holding it', async () => {
      expect(
        await read(2, base => [chunks(base, 1, 2), spaceLeaf(run(0)), spaceLeaf(run(1))], 0),
      ).toContain('O4')
    })
  })

  it('refuses a chunk named for another spot', async () => {
    const { doc } = await lines(65)
    expect(
      await rules(
        doc.map(record =>
          record.type === 'overlay' && record.name === 'example.lines//entries/chunk'
            ? { ...record, name: 'example.lines//values/chunk' }
            : record,
        ),
      ),
    ).toEqual(['O4'])
  })
})

describe('Bounding values as read', () => {
  // A leaf of 16 KiB, each chunk naming the one before it 64 times: 16384 * 64^(levels - 1) lines.
  async function repeated(levels: number): Promise<unknown[]> {
    const written = await lines(1)
    const chunks: unknown[] = [leaf(Array(16384).fill(0))]
    for (let level = 1; level < levels; level++) {
      chunks.push({
        type: 'overlay',
        name: 'example.lines/value/chunks',
        value: Array(64).fill(written.base + level - 1),
      })
    }
    return withChunks(written, chunks, { entries: [written.base + levels - 1] })
  }

  it('reads repeated chunks within the host’s item budget', async () => {
    const doc = await repeated(2)
    expect(await rules(doc)).toEqual([])
    const read = await MicroSBOMOverlays.load(doc, identity, REGISTRY)
    const [path = []] = read.subjects('example.lines')
    expect(read.get('example.lines', path)).toHaveLength(16384 * 64)
    await expect(
      MicroSBOMOverlays.load(doc, identity, REGISTRY, { itemBudget: 16384 * 64 }),
    ).rejects.toEqual(new GraphBudgetError('itemBudget', 16384 * 64))
  })

  it('refuses a small document holding more items than its budget, before building them', async () => {
    const doc = await repeated(5)
    expect(JSON.stringify(doc).length).toBeLessThan(40_000)
    const refused = new GraphBudgetError('itemBudget', GRAPH_ITEM_FLOOR)
    await expect(MicroSBOMOverlays.load(doc, identity, REGISTRY)).rejects.toEqual(refused)
    await expect(validateMicroSBOM(doc, REGISTRY)).rejects.toEqual(refused)
  })

  it('reads a large document past the floor, its budget scaled by its size', async () => {
    const store = newStore()
    const packages = Array.from({ length: 160 }, (_, at) =>
      store.add(pkg(`pkg:npm/q${at}@1`)),
    )
    app(
      store,
      packages.map(at => store.add(dep(at))),
    )
    const overlays = new MicroSBOMOverlays(store, REGISTRY)
    // Each package holds half the advisories, each with links of its own.
    const advisories = Array.from({ length: 260 }, (_, k) => ({
      id: `EX-${k}`,
      links: Array.from({ length: 300 }, (_, j) => ({ url: `https://example.com/${k}/${j}` })),
    }))
    for (const [at, node] of packages.entries()) {
      for (let k = 0; k < 130; k++) {
        overlays.set('example.affects', [node], advisories[(at + k) % 260] ?? { id: '' })
      }
    }
    const doc = await overlays.document()
    expect(graphItemBudget(doc)).toBeGreaterThan(GRAPH_ITEM_FLOOR)
    await expect(
      MicroSBOMOverlays.load(doc, identity, REGISTRY, { itemBudget: GRAPH_ITEM_FLOOR }),
    ).rejects.toEqual(new GraphBudgetError('itemBudget', GRAPH_ITEM_FLOOR))
    expect(await rules(doc)).toEqual([])
    const read = await MicroSBOMOverlays.load(doc, identity, REGISTRY)
    expect([...read.subjects('example.affects')]).toHaveLength(160)
  }, 60_000)

  async function least(accepts: (itemBudget: number) => Promise<unknown>): Promise<number> {
    const within = (itemBudget: number) =>
      accepts(itemBudget).then(
        () => true,
        (error: unknown) => {
          if (!(error instanceof GraphBudgetError)) {
            throw error
          }
          return false
        },
      )
    let low = 0
    let high = GRAPH_ITEM_FLOOR
    while (low + 1 < high) {
      const middle = Math.floor((low + high) / 2)
      if (await within(middle)) {
        high = middle
      } else {
        low = middle
      }
    }
    return high
  }

  const loading = (doc: readonly unknown[]) =>
    least(itemBudget => MicroSBOMOverlays.load(doc, identity, REGISTRY, { itemBudget }))
  const validating = (doc: readonly unknown[]) =>
    least(async itemBudget => {
      expect(await validateMicroSBOM(doc, REGISTRY, { itemBudget })).toEqual([])
    })

  it('counts as many items in validating as in loading', async () => {
    const doc = await (await written()).document()
    expect(await validating(doc)).toBe(await loading(doc))
  })

  it('counts a refused item once in validating', async () => {
    const doc: readonly unknown[] = await (await written()).document()
    const refused = doc.map(record =>
      isObject(record) && record['name'] === 'example.link/url' && Array.isArray(record['entries'])
        ? { ...record, entries: [...record['entries'].slice(0, -1), 7] }
        : record,
    )
    const problems = (read: readonly unknown[]) =>
      least(async itemBudget => {
        await validateMicroSBOM(read, REGISTRY, { itemBudget })
      })
    expect(await rules(refused)).toContain('O3')
    expect(await problems(refused)).toBeLessThanOrEqual(await problems(doc))
  })

  it('counts an item no value holds, in validating as in loading', async () => {
    const store = newStore()
    const [one = -1, two = -1] = [store.add(pkg('pkg:npm/a@1')), store.add(pkg('pkg:npm/b@1'))]
    app(store, [store.add(dep(one)), store.add(dep(two))])
    const affected = async (names: readonly string[]) => {
      const overlays = new MicroSBOMOverlays(store, REGISTRY)
      for (const name of names) {
        overlays.set('example.affects', [one], { id: `EX-${name}`, links: [{ url: `https://example.com/${name}` }] })
      }
      return overlays.document()
    }
    const held = await affected(['a'])
    const affects = held.find(record => record.type === 'overlay' && record.name === 'example.affects')
    // Both advisories are items, but only the first is held.
    const unheld = (await affected(['a', 'b'])).map(record =>
      record.type === 'overlay' && record.name === 'example.affects' ? affects : record,
    )
    expect(await rules(unheld)).toEqual([])
    expect(await validating(unheld)).toBe(await loading(unheld))
    expect(await loading(unheld)).toBeGreaterThan(await loading(held))
  })

  it('counts the elements of a record’s own repeated chunks', async () => {
    const written = await lines(1)
    const chunks: unknown[] = [
      { type: 'overlay', name: 'example.lines/entries/chunk', value: Array(64).fill([0]) },
    ]
    for (let level = 1; level < 5; level++) {
      chunks.push({
        type: 'overlay',
        name: 'example.lines/entries/chunks',
        value: Array(64).fill(written.base + level - 1),
      })
    }
    const doc = withChunks(written, chunks, { entries: written.base + 4 })
    await expect(MicroSBOMOverlays.load(doc, identity, REGISTRY)).rejects.toEqual(
      new GraphBudgetError('itemBudget', GRAPH_ITEM_FLOOR),
    )
  })

  it('refuses a chain of chunks deeper than the stack as not chunked as §8 says', async () => {
    const written = await lines(2)
    const depth = 50_000
    const chunks: unknown[] = [leaf([0, 1])]
    for (let level = 1; level < depth; level++) {
      chunks.push({
        type: 'overlay',
        name: 'example.lines/value/chunks',
        value: [written.base + level - 1],
      })
    }
    const doc = withChunks(written, chunks, { entries: [written.base + depth - 1] })
    expect(await rules(doc)).toEqual(['O4'])
    await expect(MicroSBOMOverlays.load(doc, identity, REGISTRY)).rejects.toThrow(
      'O4: overlay example.lines/value of declaration 7 is not chunked as §8 says',
    )
  })
})

describe('Reading values as deep as they nest', () => {
  const deeper = new GraphOverlayError(
    'O3',
    'x',
    `has a value nesting deeper than ${GRAPH_MAX_VALUE_DEPTH}`,
  )
  it('counts a chunked list as one list, however tall its tree', () => {
    const pool = new GraphRecordPool()
    const nested = (depth: number): unknown => (depth ? [nested(depth - 1)] : 1)
    const type: GraphValueType = { type: 'json' }
    for (const [depth, refused] of [
      [GRAPH_MAX_VALUE_DEPTH, false],
      [GRAPH_MAX_VALUE_DEPTH + 1, true],
    ] as const) {
      const root = pool.list('x/values', Array.from({ length: 600 }, (_, at) => [at, nested(depth - 1)]))
      const placed = pool.place(0)
      const records = new Map(
        placed.map(({ name, text, ref }) => [graphRecordPosition(ref), { name, value: JSON.parse(text) }]),
      )
      const position = root instanceof GraphRecordRef ? graphRecordPosition(root) : -1
      const read = () => new GraphRecordReader(records).values('x/values', position, Infinity, 'x', type)
      if (refused) {
        expect(read).toThrow(deeper)
      } else {
        expect(read()).toHaveLength(600)
      }
    }
  })
})

describe('Reading chunks', () => {
  const BASE62 = '0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ'
  const cuts = (symbol: string) => xxh32(JSON.stringify(symbol)) < (symbol.length + 2) * 2 ** 20

  type Placed = ReturnType<GraphRecordPool['place']>

  function readerOf(placed: Placed, extra: [number, { name: string; value: unknown }][] = []) {
    const records = new Map<number, { name: string; value: unknown }>(extra)
    for (const { name, text, ref } of placed) {
      records.set(graphRecordPosition(ref), { name, value: JSON.parse(text) })
    }
    return new GraphRecordReader(records)
  }

  it('splits a chunk two columns share by the width of each', () => {
    // c×7 e ends one column at width 1 after a leaf of 16 KiB, and is cut after ce at width 2.
    const [c = '', e = ''] =
      [...BASE62]
        .flatMap(c => [...BASE62].map(e => [c, e]))
        .find(([c = '', e = '']) => !cuts(c) && !cuts(e) && !cuts(c + c) && cuts(c + e)) ?? []
    expect(c && e).toBeTruthy()
    const leaf = `${c.repeat(7)}${e}`
    const narrow = `${c.repeat(Math.ceil(16384 / 3))}${leaf}`
    const wide = `${leaf}${c.repeat(600)}`
    const pool = new GraphRecordPool()
    const roots = [pool.column('x/column', narrow, 1), pool.column('x/column', wide, 2)]
    const placed = pool.place(0)
    expect(placed.filter(({ text }) => text === `"${leaf}"`)).toHaveLength(1)
    const [one = -1, two = -1] = roots.map(root =>
      root instanceof GraphRecordRef ? graphRecordPosition(root) : -1,
    )
    for (const reversed of [false, true]) {
      const reader = readerOf(placed)
      const reads = [
        () => expect(reader.column('x/column', one, Infinity, 1)).toBe(narrow),
        () => expect(reader.column('x/column', two, Infinity, 2)).toBe(wide),
      ]
      for (const read of reversed ? reads.toReversed() : reads) {
        read()
      }
    }
  })

  it('counts a values chunk in full wherever a record names it', () => {
    const pool = new GraphRecordPool()
    const type: GraphValueType = { type: 'list', items: { type: 'natural' } }
    const values = Array.from({ length: 40 }, (_, at) => [long(at), long(at + 1)])
    const root = pool.list('x/values', values)
    const placed = pool.place(0)
    const position = root instanceof GraphRecordRef ? graphRecordPosition(root) : -1
    const records = new Map(
      placed.map(({ name, text, ref }) => [graphRecordPosition(ref), { name, value: JSON.parse(text) }]),
    )
    // Each value: one for its place in the list, one for itself, two elements.
    const once = values.length * 4
    const reader = new GraphRecordReader(records, 2 * once)
    expect(reader.values('x/values', position, Infinity, 'x', type)).toHaveLength(40)
    expect(reader.values('x/values', position, Infinity, 'x', type)).toHaveLength(40)
    expect(() => reader.values('x/values', position, Infinity, 'x', type)).toThrow(
      new GraphBudgetError('itemBudget', 2 * once),
    )
  })

  it('refuses a chunk that names a later one, though read before', () => {
    const pool = new GraphRecordPool()
    const root = pool.list('x/value', longs.slice(0, 2000))
    const placed = pool.place(10)
    const held = placed.find(({ ref }) => ref === root)
    expect(held?.name).toBe('x/value/chunks')
    const reader = readerOf(placed, [[5, { name: 'x/value/chunks', value: JSON.parse(held?.text ?? '[]') }]])
    expect(reader.list('x/value', held ? graphRecordPosition(held.ref) : -1, Infinity)).toHaveLength(2000)
    expect(() => reader.list('x/value', 5, Infinity)).toThrow(/O4: overlay x\/value names \d+, no earlier chunk/)
  })

  it('refuses a value that is no list where its type has one', async () => {
    expect(await rules(withChunks(await lines(3), [], { entries: ['x'] }))).toEqual(['O3'])
  })

  it('writes no member a value leaves undefined', async () => {
    const store = newStore()
    app(store, [store.add(dep(store.add(pkg('pkg:npm/p@1'))))])
    const overlays = new MicroSBOMOverlays(store, REGISTRY)
    const [node = -1] = (await store.numbering()).table('package')
    const advisory: { id: string; aliases?: readonly string[] } = { id: 'EX-1' }
    Object.defineProperty(advisory, 'aliases', { value: undefined, enumerable: true })
    overlays.set('example.affects', [node], advisory)
    const doc = await overlays.document()
    expect(JSON.stringify(doc.filter(record => record.type === 'overlay'))).not.toContain('aliases')
    expect(await rules(doc)).toEqual([])
  })
})

describe('Ordering chunks', () => {
  it('orders by level before name, then by JSON as written', () => {
    const pool = new GraphRecordPool()
    const leafRecord = pool.record('z.leaf', 2)
    pool.record('a.holder', [leafRecord])
    pool.record('z.leaf', 1)
    expect(pool.place(10).map(({ name, text }) => [name, text])).toEqual([
      ['z.leaf', '1'],
      ['z.leaf', '2'],
      ['a.holder', '[11]'],
    ])
  })
})

describe('Chunk trees', () => {
  it('keeps eight elements in place whatever their size', () => {
    const pool = new GraphRecordPool()
    const element = 'x'.repeat(200)
    expect(pool.list('x/value', Array(8).fill(element))).toHaveLength(8)
    expect(pool.list('x/value', Array(9).fill(element))).toBeInstanceOf(GraphRecordRef)
  })

  it('escapes spots as JSON Pointer does', () => {
    expect(graphChunkSpot('x', ['value', 'a/b', 'c~d', ''])).toBe(
      'x/value/a~1b/c~0d/',
    )
  })

  it('digests a value by SHA-256 of its canonical JSON, a position by its record', () => {
    const sha = (text: string) =>
      createHash('sha256').update(text).digest('hex')
    expect(graphDigest({ b: 1, a: 'x' }).toString('hex')).toBe(
      sha('{"a":"x","b":1}'),
    )
    const pool = new GraphRecordPool()
    const body = pool.record('example.link', { url: 'u' })
    expect(body).toBeInstanceOf(GraphRecordRef)
    expect(graphDigest(body).toString('hex')).toBe(sha('{"url":"u"}'))
    const holder = pool.list('x/value', Array.from({ length: 16 }, () => body))
    expect(holder).toBeInstanceOf(GraphRecordRef)
    expect(graphDigest(holder).toString('hex')).toBe(
      sha(`[${Array(16).fill(`"${sha('{"url":"u"}')}"`).join(',')}]`),
    )
  })

  function leavesOf(items: readonly unknown[]): unknown[][] {
    const pool = new GraphRecordPool()
    const root = pool.list('x/value', items)
    const records = new Map(
      pool.place(0).map(({ name, text, ref }) => [graphRecordPosition(ref), { name, value: JSON.parse(text) }]),
    )
    const leaves: unknown[][] = []
    const read = (position: number) => {
      const { name, value } = records.get(position) ?? { name: '', value: [] }
      if (name === 'x/value/chunk') {
        leaves.push(value)
      } else {
        for (const child of value) {
          read(child)
        }
      }
    }
    expect(root).toBeInstanceOf(GraphRecordRef)
    read(root instanceof GraphRecordRef ? graphRecordPosition(root) : -1)
    return leaves
  }

  it('cuts a leaf after an element of n bytes whose XXH32 is below n * 2^20, or at 16 KiB', () => {
    const items = Array.from({ length: 3000 }, (_, at) => 'x'.repeat(at % 40) + at)
    const leaves = leavesOf(items)
    expect(leaves.length).toBeGreaterThan(2)
    expect(leaves.flat()).toEqual(items)
    for (const [at, leaf] of leaves.entries()) {
      let total = 0
      const ends = leaf.map(item => {
        const size = Buffer.byteLength(JSON.stringify(item))
        total += size
        return total >= 16384 || xxh32(JSON.stringify(item)) < size * 2 ** 20
      })
      expect(ends.slice(0, -1)).not.toContain(true)
      expect(ends.at(-1) || at === leaves.length - 1).toBe(true)
    }
  })

  it('cuts a leaf at 16 KiB', () => {
    const leaves = leavesOf(Array(2500).fill(kept[0]))
    expect(leaves.map(leaf => leaf.length)).toEqual([1024, 1024, 452])
  })
})
