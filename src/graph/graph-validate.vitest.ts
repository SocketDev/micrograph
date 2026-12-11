import { describe, expect, it } from 'vitest'

import { GRAPH_MAX_DEPTH } from '../util/i-json.js'
import { MICRO_SBOM_SPEC, isObject } from '../format/document.js'
import microSBOMJson from '../format/micro-sbom-spec.json' with { type: 'json' }
import atlasJson from '../testing/test-atlas-spec.json' with { type: 'json' }
import { corpusFiles, corpusLines, field, readCorpus, text, texts } from '../testing/test-corpus.js'
import { exampleDoc } from '../testing/test-domain.js'
import { NATIVE, documentText } from '../testing/test-query.js'
import { type Random, below, random } from '../testing/test-scenarios.js'
import { type GraphSpec, compileGraphSpec } from './graph-spec.js'
import { GraphQueryEngine } from '../query/graph-query.js'
import { GraphTextError, graphCoreProblems, validateGraph } from './graph-validate.js'

const ATLAS = compileGraphSpec(atlasJson)

const HEADER = { is: 'atlas-header', spec: 'atlas', version: 1 }

// Two routes of one region from A through B; the second detours from B to
// a stop at C, past which nothing is mapped.
function atlas(): Record<string, unknown>[] {
  return [
    HEADER,
    { is: 'place', code: 'A' },
    { is: 'place', code: 'B' },
    { is: 'place', code: 'C' },
    { is: 'stop', place: 3, unmapped: true },
    { is: 'stop', place: 2, next: [4] },
    { is: 'stop', place: 1, next: [5] },
    { is: 'stop', place: 3 },
    { is: 'detour', skip: 5, take: 7 },
    { is: 'route', label: 'main', starts: [6] },
    { is: 'route', label: 'alt', starts: [6], detours: [8] },
    { is: 'region', name: 'north', routes: [9, 10] },
    { is: 'map', title: 't', regions: [11] },
  ]
}

function changed(
  at: number,
  record: Record<string, unknown>,
): Record<string, unknown>[] {
  const doc = atlas()
  doc[at] = record
  return doc
}

describe('validating a document against a spec of its own', () => {
  it('finds nothing wrong with a document that keeps its rules', async () => {
    expect(await validateGraph(ATLAS, atlas())).toEqual([])
  })

  it.each([
    [
      'a header of another spec',
      changed(0, { ...HEADER, spec: 'other' }),
      [{ rule: 'A0', at: 0, detail: "the header's spec is not atlas" }],
    ],
    [
      'an unmapped stop that goes on',
      changed(4, { is: 'stop', place: 3, unmapped: true, next: [1] }),
      [
        {
          rule: 'A4',
          at: 4,
          detail:
            'A4: record 4 is unmapped only as a place stop with no next',
        },
      ],
    ],
    [
      'a stop that names a route',
      changed(5, { is: 'stop', place: 9, next: [4] }),
      [{ rule: 'A3', at: 5, detail: 'place names no place at 9' }],
    ],
    [
      'a map with no region',
      changed(12, { is: 'map', title: 't', regions: [] }),
      [
        { rule: 'A10', at: 12, detail: 'the map has no region' },
        { rule: 'A5', at: 12, detail: 'regions is empty' },
        { rule: 'A9', at: 1, detail: 'not reachable from a map' },
        { rule: 'A9', at: 2, detail: 'not reachable from a map' },
        { rule: 'A9', at: 3, detail: 'not reachable from a map' },
        { rule: 'A9', at: 4, detail: 'not reachable from a map' },
        { rule: 'A9', at: 5, detail: 'not reachable from a map' },
        { rule: 'A9', at: 6, detail: 'not reachable from a map' },
        { rule: 'A9', at: 7, detail: 'not reachable from a map' },
        { rule: 'A9', at: 8, detail: 'not reachable from a map' },
        { rule: 'A9', at: 9, detail: 'not reachable from a map' },
        { rule: 'A9', at: 10, detail: 'not reachable from a map' },
        { rule: 'A9', at: 11, detail: 'not reachable from a map' },
      ],
    ],
    [
      'a stop that names a later one',
      changed(5, { is: 'stop', place: 2, next: [7] }),
      [
        { rule: 'A13', at: 5, detail: 'next names the later record 7' },
        { rule: 'A9', at: 4, detail: 'not reachable from a map' },
      ],
    ],
    [
      'a detour that takes the stop it skips',
      changed(8, { is: 'detour', skip: 5, take: 5 }),
      [
        {
          rule: 'A11',
          at: 10,
          detail: 'two detours of the route share a skip, or a take is a skip',
        },
        { rule: 'A9', at: 7, detail: 'not reachable from a map' },
      ],
    ],
    [
      'two equal routes',
      changed(10, { is: 'route', label: 'main', starts: [6] }),
      [
        { rule: 'A9', at: 7, detail: 'not reachable from a map' },
        { rule: 'A9', at: 8, detail: 'not reachable from a map' },
        { rule: 'A8', at: 10, detail: 'equal to record 9' },
      ],
    ],
    [
      'a place no stop is at',
      [...atlas().slice(0, 4), { is: 'place', code: 'D' }].concat(
        atlas()
          .slice(4)
          .map(record => shifted(record)),
      ),
      [{ rule: 'A9', at: 4, detail: 'not reachable from a map' }],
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
      await validateGraph(spec, changed(12, { is: 'map', regions: [11] })),
    ).toEqual([
      {
        rule: 'A14',
        at: 12,
        detail: 'Record 12 has no title as its form gives it',
      },
    ])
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
    const doc = [
      HEADER,
      { is: 'place', code: 'A' },
      { is: 'stop', place: 1 },
      { is: 'route', label: 'main', starts: [2] },
      { is: 'route', label: 'alt', starts: [2] },
      { is: 'region', name: 'north', routes: [3], near: [6] },
      { is: 'region', name: 'south', routes: [4], near: [5] },
      { is: 'map', title: 't', regions: [5, 6] },
    ]
    const forward = atlasJson.references.forward
    expect(await validateGraph(withNear([...forward, near]), doc)).toEqual([])
    expect(await validateGraph(withNear([near, ...forward]), doc)).toEqual([])
    const oneWay = doc.map((record, at) =>
      at === 6 ? { is: 'region', name: 'south', routes: [4] } : record,
    )
    expect(await validateGraph(withNear([near, ...forward]), oneWay)).toEqual([
      { rule: 'A13', at: 5, detail: 'near names the later record 6' },
    ])
  })
})

function shifted(record: Record<string, unknown>): Record<string, unknown> {
  return Object.fromEntries(
    Object.entries(record).map(([name, value]) => [
      name,
      name === 'is' || name === 'label' || name === 'name' || name === 'title'
        ? value
        : typeof value === 'number'
          ? value + (value >= 4 ? 1 : 0)
          : Array.isArray(value)
            ? value.map(entry => entry + (entry >= 4 ? 1 : 0))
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
  if (!Array.isArray(doc)) {
    throw new Error(`${name} is no array`)
  }
  const specs = SPECS_NAMED[String(field(doc[0], 'spec'))]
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

function mutate(doc: unknown[], next: Random): void {
  const at = below(next, doc.length)
  const record = doc[at]
  if (!isObject(record)) {
    return
  }
  const names = Object.keys(record)
  const name = names[below(next, names.length)] ?? ''
  const value = record[name]
  const choice = below(next, 14)
  if (choice < 4) {
    doc[at] = { ...record, [name]: MEMBER_VALUES[below(next, MEMBER_VALUES.length)]?.(next, doc.length) }
  } else if (choice < 8) {
    const other = doc.filter(each => isObject(each) && name in each)
    const from = other[below(next, other.length)]
    doc[at] = { ...record, [name]: isObject(from) ? from[name] : undefined }
  } else if (choice < 9 && Array.isArray(value)) {
    const other = doc.filter(each => isObject(each) && Array.isArray(each[name]))
    const from = other[below(next, other.length)]
    doc[at] = { ...record, [name]: [...value, ...(isObject(from) && Array.isArray(from[name]) ? from[name] : [])] }
  } else if (choice < 10 && Array.isArray(value)) {
    doc[at] = { ...record, [name]: [...value].reverse() }
  } else if (choice < 12) {
    const { [name]: _, ...rest } = record
    doc[at] = rest
  } else if (choice < 13) {
    doc[at] = [doc[below(next, doc.length)], 'text', null, []][below(next, 4)]
  } else {
    doc.splice(at, 1)
  }
}

async function bothCoreProblems(spec: GraphSpec, doc: readonly unknown[], bytes = documentText(doc)) {
  const native = await NATIVE.coreProblemsOf(new NATIVE.NativeSpec(spec.source), bytes)
  return {
    native: native.map(({ rule, at, detail }) => ({ rule, at, detail })),
    ts: (await graphCoreProblems(spec, doc)).problems,
  }
}

// The rules the random edits break, so that a generator breaking fewer fails.
const REACHED: readonly string[] = [
  'A0', 'A10', 'A2', 'A3', 'A4', 'A5', 'A6', 'A7', 'A8', 'A9', 'E3', 'E5', 'W0', 'W1', 'W10', 'W11', 'W12', 'W14', 'W2', 'W3', 'W3b', 'W3c', 'W3d', 'W4', 'W5', 'W6', 'W7', 'W8',
]

describe('the native core rules', () => {
  it.each(corpusLines('format/validate.jsonl').map(each => [text(each, 'name'), each] as const))(
    'agree on %s',
    async (_, each) => {
      const document = field(each, 'document')
      if (!Array.isArray(document)) {
        throw new Error('The case has no document')
      }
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
      const doc = [...source.doc]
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

  it('agree on values nested as deep as a document may', async () => {
    const deep = `${'['.repeat(GRAPH_MAX_DEPTH - 2)}1${']'.repeat(GRAPH_MAX_DEPTH - 2)}`
    const json = `${JSON.stringify(exampleDoc()).slice(0, -1)},{"type":"package","id":"x","more":${deep}},{"type":"dependency","package":${deep}}]`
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
    const records = [
      String.raw`{"type":"package","\u0069d":"a"}`,
      String.raw`{"\u0074ype":"dependency","package":1,"dependsOn":[1.5]}`,
      String.raw`{"type":"dependency","package":1,"dir\u0065ct":true,"dependsOn":[]}`,
    ]
    const json = `${JSON.stringify(exampleDoc()).slice(0, -1)},${records.join(',')}]`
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
