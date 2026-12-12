import { describe, expect, it } from 'vitest'

import { GRAPH_MAX_DEPTH } from '../util/i-json.js'
import { MICRO_SBOM_SPEC, isObject } from '../format/document.js'
import microSBOMJson from '../format/micro-sbom-spec.json' with { type: 'json' }
import atlasJson from '../testing/test-atlas-spec.json' with { type: 'json' }
import { corpusFiles, corpusLines, field, readCorpus, text, texts } from '../testing/test-corpus.js'
import { example } from '../testing/test-domain.js'
import { NATIVE, documentText } from '../testing/test-query.js'
import { type Random, below, random } from '../testing/test-scenarios.js'
import { laidOut } from '../testing/test-record-list.js'
import { type GraphSpec, GraphSpecError, compileGraphSpec } from './graph-spec.js'
import { GraphQueryEngine } from '../query/graph-query.js'
import { graphCoreProblems, graphExtensionProblems, validateGraph } from './graph-validate.js'
import { GraphTextError } from './graph-errors.js'

const ATLAS = compileGraphSpec(atlasJson)

type Doc = { [member: string]: unknown }

// Two routes of one region from A through B; the second detours from B to
// a stop at C, past which nothing is mapped.
function atlasList(): Record<string, unknown>[] {
  return [
    { type: 'place', code: 'A' },
    { type: 'place', code: 'B' },
    { type: 'place', code: 'C' },
    { type: 'stop', place: 2, unmapped: true },
    { type: 'stop', place: 1, next: [3] },
    { type: 'stop', place: 0, next: [4] },
    { type: 'stop', place: 2 },
    { type: 'detour', skip: 4, take: 6 },
    { type: 'route', label: 'main', starts: [5] },
    { type: 'route', label: 'alt', starts: [5], detours: [7] },
    { type: 'region', name: 'north', routes: [8, 9] },
    { type: 'map', title: 't', regions: [10] },
  ]
}

function atlas(): Doc {
  return laidOut(ATLAS, atlasList())
}

function changed(at: number, record: Record<string, unknown>): Doc {
  const list = atlasList()
  list[at] = record
  return laidOut(ATLAS, list)
}

function unreachable(...places: [string, number][]) {
  return places.map(([block, at]) => ({ rule: 'A9', block, at, detail: 'not reachable from a map' }))
}

describe('validating a document against a spec of its own', () => {
  it('finds nothing wrong with a document that keeps its rules', async () => {
    expect(await validateGraph(ATLAS, atlas())).toEqual([])
  })

  it.each([
    [
      'a document of another spec',
      { ...atlas(), spec: 'other' },
      [{ rule: 'A0', detail: "the document's spec is not atlas" }],
    ],
    [
      'an unmapped stop that goes on',
      changed(3, { type: 'stop', place: 2, unmapped: true, next: [4] }),
      [{ rule: 'A4', block: 'stop', at: 0, detail: 'A4: stop 0 is unmapped only as a place stop with no next' }],
    ],
    [
      'a stop that names a place past the place block',
      { ...atlas(), s: [{ p: 2, u: true }, { n: [0], p: 9 }, { n: [1], p: 0 }, { p: 2 }] },
      [{ rule: 'A3', block: 'stop', at: 1, detail: 'place names no place at 9' }],
    ],
    [
      'a map with no region',
      changed(11, { type: 'map', title: 't', regions: [] }),
      [
        { rule: 'A10', block: 'map', at: 0, detail: 'the map has no region' },
        { rule: 'A5', block: 'map', at: 0, detail: 'regions is empty' },
        ...unreachable(
          ['place', 0], ['place', 1], ['place', 2],
          ['stop', 0], ['stop', 1], ['stop', 2], ['stop', 3],
          ['detour', 0], ['route', 0], ['route', 1], ['region', 0],
        ),
      ],
    ],
    [
      'a stop that names a later one',
      changed(4, { type: 'stop', place: 1, next: [6] }),
      [
        { rule: 'A13', block: 'stop', at: 1, detail: 'next names the later stop 3' },
        ...unreachable(['stop', 0]),
      ],
    ],
    [
      'a detour that takes the stop it skips',
      changed(7, { type: 'detour', skip: 4, take: 4 }),
      [
        {
          rule: 'A11',
          block: 'route',
          at: 1,
          detail: 'two detours of the route share a skip, or a take is a skip',
        },
        ...unreachable(['stop', 3]),
      ],
    ],
    [
      'two equal routes',
      changed(9, { type: 'route', label: 'main', starts: [5] }),
      [
        ...unreachable(['stop', 3], ['detour', 0]),
        { rule: 'A8', block: 'route', at: 1, detail: 'equal to route 0' },
      ],
    ],
    [
      'a place no stop is at',
      laidOut(ATLAS, [
        ...atlasList().slice(0, 3),
        { type: 'place', code: 'D' },
        ...atlasList().slice(3).map(record => shifted(record)),
      ]),
      unreachable(['place', 3]),
    ],
  ])('reports %s', async (_, doc, problems) => {
    expect(await validateGraph(ATLAS, doc)).toEqual(problems)
  })

  it('stops at a record missing a member, under a rule of its own', async () => {
    const spec = compileGraphSpec({
      ...atlasJson,
      rules: { ...atlasJson.rules, member: 'A14' },
    })
    expect(
      await validateGraph(spec, changed(11, { type: 'map', regions: [10] })),
    ).toEqual([
      {
        rule: 'A14',
        block: 'map',
        at: 0,
        detail: 'A14: map 0 has no title as its form gives it',
      },
    ])
  })

  it('reads records by their short keys, ignoring members of none and unknown blocks', async () => {
    const doc = atlas()
    expect(await validateGraph(ATLAS, { ...doc, extra: [1], p: [{ c: 'A' }, { c: 'B', code: 'X' }, { c: 'C' }] })).toEqual([])
    expect(await validateGraph(ATLAS, { ...doc, p: [{ code: 'A' }, { c: 'B' }, { c: 'C' }] })).toEqual([
      { rule: 'A3', block: 'place', at: 0, detail: 'A3: place 0 has no code as its form gives it' },
    ])
  })

  it.each([
    ['a block before the version', { spec: 'atlas', p: [{ c: 'A' }], version: 1 }, 'version is out of its place'],
    ['blocks out of order', { spec: 'atlas', version: 1, s: [{ p: 0 }], p: [{ c: 'A' }] }, 'p is out of its place'],
    ['a block that is no list', { ...atlas(), p: { c: 'A' } }, 'block p is no list of records'],
    ['an empty block', { ...atlas(), d: [] }, 'block d is empty'],
  ])('refuses %s alone, under the block rule', async (_, doc, detail) => {
    expect(await validateGraph(ATLAS, doc)).toEqual([{ rule: 'A7', detail }])
  })

  it.each([
    ['no object', [], 'A0', 'the document is no JSON object'],
    ['no version', { spec: 'atlas' }, 'A1', 'the document has no version'],
    ['another version', { spec: 'atlas', version: 2 }, 'A1', 'no reader for version 2'],
  ])('refuses a document with %s alone', async (_, doc, rule, detail) => {
    expect(await validateGraph(ATLAS, doc)).toEqual([{ rule, detail }])
  })
})

describe('later records within a cycle', () => {
  it('may be named over every edge the spec lets a cycle name', async () => {
    const near = { kind: 'region', slot: 'near', within: 'cycle' }
    const withNear = (forward: readonly unknown[]) =>
      compileGraphSpec({
        ...atlasJson,
        kinds: atlasJson.kinds.map(kind =>
          kind.name === 'region'
            ? {
                ...kind,
                slots: [
                  ...kind.slots,
                  { role: 'near', arity: 'set', target: 'region' },
                ],
                keys: { ...kind.keys, near: 'e' },
              }
            : kind,
        ),
        cycles: {
          ...atlasJson.cycles,
          through: [
            ...atlasJson.cycles.through,
            { kind: 'region', slot: 'near' },
          ],
        },
        references: { ...atlasJson.references, forward },
      })
    const list = [
      { type: 'place', code: 'A' },
      { type: 'stop', place: 0 },
      { type: 'route', label: 'main', starts: [1] },
      { type: 'route', label: 'alt', starts: [1] },
      { type: 'region', name: 'north', routes: [2], near: [5] },
      { type: 'region', name: 'south', routes: [3], near: [4] },
      { type: 'map', title: 't', regions: [4, 5] },
    ]
    const spec = withNear([near])
    const doc = laidOut(spec, list)
    const forward = atlasJson.references.forward
    expect(await validateGraph(withNear([...forward, near]), doc)).toEqual([])
    expect(await validateGraph(withNear([near, ...forward]), doc)).toEqual([])
    const oneWay = laidOut(
      spec,
      list.map((record, at) => (at === 5 ? { type: 'region', name: 'south', routes: [3] } : record)),
    )
    expect(await validateGraph(withNear([near, ...forward]), oneWay)).toEqual([
      { rule: 'A13', block: 'region', at: 0, detail: 'near names the later region 1' },
    ])
  })
})

function shifted(record: Record<string, unknown>): Record<string, unknown> {
  return Object.fromEntries(
    Object.entries(record).map(([name, value]) => [
      name,
      name === 'type' || name === 'label' || name === 'name' || name === 'title'
        ? value
        : typeof value === 'number'
          ? value + (value >= 3 ? 1 : 0)
          : Array.isArray(value)
            ? value.map(entry => entry + (entry >= 3 ? 1 : 0))
            : value,
    ]),
  )
}

// MicroSBOM with no edge a cycle may pass through, so that W6 has cycles to report.
const ACYCLIC_MICRO_SBOM = compileGraphSpec({ ...microSBOMJson, cycles: { ...microSBOMJson.cycles, through: [] } })

const SPECS_NAMED: Readonly<Record<string, readonly (readonly [string, GraphSpec])[]>> = {
  atlas: [['', ATLAS]],
  'micro-sbom': [
    ['', MICRO_SBOM_SPEC],
    [' with no cycles', ACYCLIC_MICRO_SBOM],
  ],
}

const CORE_DOCUMENTS = corpusFiles('documents', '.json').flatMap(name => {
  const doc: unknown = JSON.parse(readCorpus(`documents/${name}`))
  if (!isObject(doc)) {
    throw new Error(`${name} is no object`)
  }
  const specs = SPECS_NAMED[String(doc['spec'])]
  if (!specs) {
    throw new Error(`${name} names no spec this test knows`)
  }
  return specs.map(([variant, spec]) => ({ name: `${name}${variant}`, spec, doc }))
})

const MEMBER_VALUES: readonly ((next: Random, size: number) => unknown)[] = [
  (next, size) => below(next, size + 4) - 2,
  (next, size) => [below(next, size + 2), below(next, size + 2)],
  (next, size) => [below(next, size)],
  () => [],
  () => 2 ** 31,
  () => 1.5,
  () => 'x',
  () => null,
  () => true,
  () => ({}),
]

function blocksOf(doc: Doc): unknown[][] {
  return Object.values(doc).flatMap(block => (Array.isArray(block) ? [block] : []))
}

function mutate(doc: Doc, next: Random): void {
  const choice = below(next, 18)
  if (choice >= 16) {
    const member = choice === 16 ? 'spec' : 'version'
    doc[member] = MEMBER_VALUES[below(next, MEMBER_VALUES.length)]?.(next, 2)
    return
  }
  const keys = Object.keys(doc).filter(key => Array.isArray(doc[key]))
  const key = keys[below(next, keys.length)] ?? ''
  const found = doc[key]
  const block: unknown[] = Array.isArray(found) ? [...found] : []
  doc[key] = block
  if (choice === 14) {
    const { [key]: moved, ...rest } = doc
    for (const name of Object.keys(doc)) {
      Reflect.deleteProperty(doc, name)
    }
    Object.assign(doc, { [key]: moved }, rest)
    return
  }
  if (choice === 15) {
    doc[key] = block.length ? block.slice(0, 1) : 'text'
    return
  }
  const at = below(next, block.length)
  const record = block[at]
  if (!isObject(record)) {
    return
  }
  const names = Object.keys(record)
  const name = names[below(next, names.length)] ?? ''
  const value = record[name]
  const records = blocksOf(doc).flat()
  if (choice < 4) {
    block[at] = { ...record, [name]: MEMBER_VALUES[below(next, MEMBER_VALUES.length)]?.(next, block.length) }
  } else if (choice < 8) {
    const other = records.filter(each => isObject(each) && name in each)
    const from = other[below(next, other.length)]
    block[at] = { ...record, [name]: isObject(from) ? from[name] : undefined }
  } else if (choice < 9 && Array.isArray(value)) {
    const other = records.filter(each => isObject(each) && Array.isArray(each[name]))
    const from = other[below(next, other.length)]
    block[at] = { ...record, [name]: [...value, ...(isObject(from) && Array.isArray(from[name]) ? from[name] : [])] }
  } else if (choice < 10 && Array.isArray(value)) {
    block[at] = { ...record, [name]: [...value].reverse() }
  } else if (choice < 12) {
    const { [name]: _, ...rest } = record
    block[at] = rest
  } else if (choice < 13) {
    block[at] = [block[below(next, block.length)], 'text', null, []][below(next, 4)]
  } else {
    block.splice(at, 1)
  }
}

async function bothCoreProblems(spec: GraphSpec, doc: unknown, bytes = documentText(doc)) {
  const native = await NATIVE.coreProblemsOf(new NATIVE.NativeSpec(spec.source), bytes)
  return {
    native: native.map(({ rule, block, at, detail }) => ({ rule, block, at, detail })),
    ts: (await graphCoreProblems(spec, doc)).problems,
  }
}

// The rules the random edits break, so that a generator breaking fewer fails.
const REACHED: readonly string[] = [
  'A0', 'A1', 'A10', 'A11', 'A2', 'A3', 'A4', 'A5', 'A6', 'A7', 'A8', 'A9', 'E3', 'E5', 'W0', 'W1', 'W10', 'W11', 'W12', 'W14', 'W2', 'W3', 'W3b', 'W3c', 'W3d', 'W4', 'W5', 'W6', 'W7', 'W8',
]

describe('the native core rules', () => {
  it.each(corpusLines('format/validate.jsonl').map(each => [text(each, 'name'), each] as const))(
    'agree on %s',
    async (_, each) => {
      const document = field(each, 'document')
      const { native, ts } = await bothCoreProblems(MICRO_SBOM_SPEC, document)
      expect(native).toEqual(ts)
    },
  )

  it.each(CORE_DOCUMENTS.map(each => [each.name, each] as const))('agree on %s', async (_, { spec, doc }) => {
    const { native, ts } = await bothCoreProblems(spec, doc)
    expect(native).toEqual(ts)
  })

  it('agree on randomly edited documents', { timeout: 60_000 }, async () => {
    const reached = new Set<string>()
    for (let seed = 1; seed <= 2000; seed++) {
      const next = random(Math.imul(seed, 0x9e3779b1))
      const source = CORE_DOCUMENTS[below(next, CORE_DOCUMENTS.length)]
      if (!source) {
        throw new Error('No corpus documents')
      }
      const doc: Doc = { ...source.doc }
      for (let edits = 1 + below(next, 3); edits > 0; edits--) {
        mutate(doc, next)
      }
      const { native, ts } = await bothCoreProblems(source.spec, doc)
      expect(native, `seed ${seed} on ${source.name}`).toEqual(ts)
      for (const { rule } of ts) {
        reached.add(rule)
      }
    }
    expect([...reached].sort()).toEqual(REACHED)
  })

  it('agree on breaks of the micro-sbom layout, ignoring a member of no block', async () => {
    const { spec, version, k, ...rest }: Doc = JSON.parse(example('micro-sbom.md'))
    const doc = { spec, version, k, ...rest }
    const problems = async (edited: Doc) => {
      const { native, ts } = await bothCoreProblems(MICRO_SBOM_SPEC, edited)
      expect(native).toEqual(ts)
      return ts
    }
    const broken = (detail: string) => [{ rule: 'W11', detail }]
    expect(await problems({ spec, version, ...rest, k })).toEqual(broken('k is out of its place'))
    expect(await problems({ ...doc, k: { i: 'a' } })).toEqual(broken('block k is no list of records'))
    expect(await problems({ ...doc, k: [] })).toEqual(broken('block k is empty'))
    expect(await problems({ spec, version, x: [{ i: 'a' }], k, ...rest, y: 1 })).toEqual(await problems(doc))
  })

  it('agree that a reference within one kind points at an earlier record (W10)', async () => {
    const doc = (d: Doc[], direct: number) => ({
      spec: 'micro-sbom',
      version: 1,
      k: [{ i: 'pkg:npm/a@1' }, { i: 'pkg:npm/b@1' }],
      d,
      g: [{ n: 'main', d: [direct] }],
      m: [{ k: 'app', d: [0] }],
      w: [{ r: 0, m: [0] }],
      p: [{ t: 'npm', w: [0] }],
    })
    for (const [edited, expected] of [
      [doc([{ p: 1 }, { p: 0, d: [0] }], 1), []],
      [doc([{ p: 0, d: [1] }, { p: 1 }], 0), [{ rule: 'W10', block: 'dependency', at: 0 }]],
    ] as const) {
      const { native, ts } = await bothCoreProblems(MICRO_SBOM_SPEC, edited)
      expect(native).toEqual(ts)
      expect(ts).toMatchObject(expected)
    }
  })

  it('agree on values nested as deep as a document may', async () => {
    const deep = `${'['.repeat(GRAPH_MAX_DEPTH - 3)}1${']'.repeat(GRAPH_MAX_DEPTH - 3)}`
    const json = example('micro-sbom.md')
      .replace('"k": [', `"k": [{"i":"x","more":${deep}},`)
      .replace('"d": [', `"d": [{"p":${deep}},`)
    const { native, ts } = await bothCoreProblems(MICRO_SBOM_SPEC, JSON.parse(json), new TextEncoder().encode(json))
    expect(native).toEqual(ts)
  })

  it.each(corpusLines('format/text.jsonl').map(each => [text(each, 'name'), each] as const))(
    'read the text of %s',
    async (_, each) => {
      const expected = field(each, 'expected')
      const refused = field(expected, 'refused')
      const bytes = new TextEncoder().encode(text(each, 'text'))
      const read = NATIVE.coreProblemsOf(new NATIVE.NativeSpec(MICRO_SBOM_SPEC.source), bytes)
      if (typeof refused === 'string') {
        await expect(read).rejects.toHaveProperty('message', `text:\n${refused}`)
        let error: unknown
        try {
          new GraphQueryEngine(NATIVE, MICRO_SBOM_SPEC, bytes)
        } catch (thrown) {
          error = thrown
        }
        expect(error).toBeInstanceOf(GraphTextError)
        expect(error).toHaveProperty('message', refused)
      } else {
        expect((await read).map(({ rule }) => rule)).toEqual(texts(field(expected, 'rules')))
      }
    },
  )

  it('refuses bytes that are not UTF-8 as text', async () => {
    const bytes = Uint8Array.from([0x5b, 0x22, 0xed, 0xa0, 0x80, 0x22, 0x5d])
    await expect(
      NATIVE.coreProblemsOf(new NATIVE.NativeSpec(MICRO_SBOM_SPEC.source), bytes),
    ).rejects.toHaveProperty('message', 'text:\nDocument text: is not UTF-8')
  })

  it('agree on escaped member names', async () => {
    const json = example('micro-sbom.md')
      .replace('"k": [', String.raw`"k": [{"\u0069":"a"},`)
      .replace(
        '"d": [',
        String.raw`"d": [{"\u0070":0,"d":[1.5]},{"p":0,"dir\u0065ct":true,"\u0064":[]},`,
      )
    const { native, ts } = await bothCoreProblems(MICRO_SBOM_SPEC, JSON.parse(json), new TextEncoder().encode(json))
    expect(native).toEqual(ts)
    expect(ts.length).toBeGreaterThan(0)
  })

  it('refuses text that is no JSON', async () => {
    await expect(
      NATIVE.coreProblemsOf(new NATIVE.NativeSpec(MICRO_SBOM_SPEC.source), new TextEncoder().encode('[{')),
    ).rejects.toThrow(/^error:\nThe document is no JSON/)
  })
})

describe('spec extensions', () => {
  it('refuses a spec that names an extension the engine has no check for', async () => {
    const spec = compileGraphSpec({
      ...microSBOMJson,
      extensions: microSBOMJson.extensions.map(extension => ({ ...extension, name: 'elsewhere' })),
    })
    await expect(graphExtensionProblems(spec, {})).rejects.toThrow(
      new GraphSpecError('Spec extension elsewhere has no registered check'),
    )
  })
})
