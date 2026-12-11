import { describe, expect, it } from 'vitest'

import { canonicalJson } from '../util/canonical-json.js'
import { GRAPH_MAX_DEPTH } from '../util/i-json.js'
import { GRAPH_MAX_VALUE_DEPTH } from '../overlay/overlay-records.js'
import { MICRO_SBOM_HEADER } from './document.js'
import {
  MICRO_SBOM_OVERLAYS,
  defineGraphOverlayRegistry,
} from '../overlay/overlay-registry.js'
import { isolated } from '../testing/test-isolation.js'
import { validateMicroSBOM } from './validate.js'

import type { Isolated, Limits } from '../testing/test-isolation.js'
import type { ScenarioName } from '../testing/test-scenarios.js'

type Doc = Record<string, unknown>[]

const PRODUCER = 10
const WORKSPACE = 9

// Members app, lib and tool; app's group brings in alpha, which brings in
// beta.
function base(): Doc {
  return [
    MICRO_SBOM_HEADER,
    { type: 'package', id: 'alpha@1' },
    { type: 'package', id: 'beta@1' },
    { type: 'dependency', package: 2 },
    { type: 'dependency', package: 1, dependsOn: [3] },
    { type: 'dependencyGroup', name: 'main', direct: [4] },
    { type: 'member', key: 'app', dependencyGroups: [5] },
    { type: 'member', key: 'lib' },
    { type: 'member', key: 'tool' },
    { type: 'workspace', root: 6, members: [6, 7, 8] },
    {
      type: 'producer',
      tool: 'example',
      source: 'manifest',
      workspaces: [WORKSPACE],
    },
  ]
}

// App reads alpha, which brings in beta; lib reads the same alpha with a beta
// that brings in gamma, by a replacement. A tie, so the beta with fewer
// children is the usual one.
function lockfile(): Doc {
  return [
    MICRO_SBOM_HEADER,
    { type: 'package', id: 'alpha@1' },
    { type: 'package', id: 'beta@1' },
    { type: 'package', id: 'gamma@1' },
    { type: 'dependency', package: 3 },
    { type: 'dependency', package: 2 },
    { type: 'dependency', package: 2, dependsOn: [4] },
    { type: 'dependency', package: 1, dependsOn: [5] },
    { type: 'replacement', from: 5, to: 6 },
    { type: 'dependencyGroup', name: 'main', direct: [7] },
    { type: 'dependencyGroup', name: 'main', direct: [7], replacements: [8] },
    { type: 'member', key: 'app', dependencyGroups: [9] },
    { type: 'member', key: 'lib', dependencyGroups: [10] },
    { type: 'workspace', root: 11, members: [11, 12] },
    { type: 'producer', tool: 'example', workspaces: [13] },
  ]
}

// Lib's group has an alpha of its own in place of the replacement.
function copiedTree(): Doc {
  const doc = lockfile()
  doc.splice(
    8,
    3,
    { type: 'dependency', package: 1, dependsOn: [6] },
    { type: 'dependencyGroup', name: 'main', direct: [7] },
    { type: 'dependencyGroup', name: 'main', direct: [8] },
  )
  return doc
}

// Alpha brings in the beta with gamma, and app's group replaces it.
function lessUsual(): Doc {
  const doc = lockfile()
  doc[7] = { ...doc[7], dependsOn: [6] }
  doc[8] = { ...doc[8], from: 6, to: 5 }
  ;[doc[9], doc[10]] = [doc[10] ?? {}, doc[9] ?? {}]
  return doc
}

// App has a second group named main, on beta unless given.
function twoMains(direct = [3]): Doc {
  const doc = inserted(base(), 6, {
    type: 'dependencyGroup',
    name: 'main',
    direct,
  })
  doc[7] = { ...doc[7], dependencyGroups: [5, 6] }
  return doc
}

function listed(dependency: number): Doc {
  const doc = lockfile()
  doc[13] = { ...doc[13], unreached: [dependency] }
  return doc
}

function changed(at: number, key: string, value: unknown): Doc {
  const doc = base()
  const record = { ...doc[at] }
  if (value === undefined) {
    delete record[key]
  } else {
    record[key] = value
  }
  doc[at] = record
  return doc
}

const REFERENCES = new Set([
  'package',
  'member',
  'dependsOn',
  'from',
  'to',
  'direct',
  'replacements',
  'dependencyGroups',
  'root',
  'members',
  'unreached',
  'workspaces',
  'scope',
])

// App's group brings in a module dependency on lib, a member of another
// workspace.
const W3B: Doc = [
  MICRO_SBOM_HEADER,
  { type: 'dependency', member: 4 },
  { type: 'dependencyGroup', name: 'main', direct: [1] },
  { type: 'member', key: 'app', dependencyGroups: [2] },
  { type: 'member', key: 'lib' },
  { type: 'workspace', root: 3, members: [3] },
  { type: 'workspace', root: 4, members: [4] },
  { type: 'producer', tool: 'example', workspaces: [5, 6] },
]

// Puts the record at `at`, moving every reference to a later record along.
function inserted(doc: Doc, at: number, record: Record<string, unknown>): Doc {
  const moved = (value: unknown): unknown =>
    typeof value === 'number'
      ? value >= at
        ? value + 1
        : value
      : Array.isArray(value)
        ? value.map(moved)
        : value
  const out = doc.map(entry =>
    Object.fromEntries(
      Object.entries(entry).map(([key, value]) => [
        key,
        REFERENCES.has(key) ? moved(value) : value,
      ]),
    ),
  )
  out.splice(at, 0, record)
  return out
}

function withRecords(...records: Record<string, unknown>[]): Doc {
  return [...base(), ...records]
}

const FILE = { file: 'manifest' }

// A record of member locations over the workspace's three members.
function definedAt(form: Record<string, unknown>): Record<string, unknown> {
  return {
    type: 'overlay',
    name: 'definedAt',
    scope: [PRODUCER, WORKSPACE],
    subjects: 3,
    ...form,
  }
}

function run(
  scenario: ScenarioName,
  input: unknown,
  limits?: Limits,
): Promise<Isolated> {
  return isolated(scenario, JSON.stringify(input), limits)
}

function returned(value: unknown) {
  return { kind: 'returned', value }
}

function threw(error: string, rule: string) {
  return { kind: 'threw', error, rule }
}

function rules(...broken: string[]) {
  return returned({ rules: broken })
}

describe.concurrent('a well-formed document', { timeout: 60_000 }, () => {
  it('validates, loads and composes to itself', async ({ expect }) => {
    expect(await run('validate', base())).toMatchObject(rules())
    expect(await run('loadOverlays', base())).toMatchObject(
      returned({ size: 10, names: [] }),
    )
    expect(await run('compose', base())).toMatchObject(
      returned({ rules: [], text: canonicalJson(base()) }),
    )
  })

  it('is the same after composing it with itself many times', async ({
    expect,
  }) => {
    const doc = withRecords(definedAt({ values: [[FILE]], column: '000' }))
    const written = canonicalJson(doc)
    expect(await run('compose', { docs: [doc] })).toMatchObject(
      returned({ text: written }),
    )
    expect(
      await run('compose', { docs: Array.from({ length: 64 }, () => doc) }),
    ).toMatchObject(returned({ text: written }))
  })

  it('keeps two producers whose graphs differ', async ({ expect }) => {
    const other = changed(8, 'key', 'tools')
    expect(await run('compose', { docs: [base(), other] })).toMatchObject(
      returned({ rules: [], nodes: 13 }),
    )
  })

  it('refuses two values of one single-valued subject', async ({ expect }) => {
    const generatedBy = (name: string) =>
      withRecords({
        type: 'overlay',
        name: 'producer',
        scope: [],
        subjects: 1,
        at: [0],
        entries: [{ name }],
      })
    expect(
      await run('compose', { docs: [generatedBy('a'), generatedBy('b')] }),
    ).toMatchObject(threw('GraphOverlayError', 'O3'))
  })
})

describe.concurrent('references', { timeout: 60_000 }, () => {
  it.for([
    ['a negative position', -1],
    ['a fraction', 1.5],
    ['a huge position', 1e300],
    ['a position past 2^31', 2 ** 31],
    ['a position past 2^32', 2 ** 32 + 4],
    ['the header', 0],
    ['a record of another type', 3],
    ['a position past the end', 11],
    ['a string', '1'],
    ['null', null],
  ] as const)(
    'refuses %s where a package is due',
    async ([, target], { expect }) => {
      expect(
        await run('validate', changed(4, 'package', target)),
      ).toMatchObject(returned({ rules: expect.arrayContaining(['W1']) }))
    },
  )

  it.for([
    ['a member that is its own package', 6, 'package', 6],
    ['a workspace that is its own root', 9, 'root', 9],
    ['a producer that is its own workspace', 10, 'workspaces', [10]],
    ['a group listing itself', 5, 'direct', [5]],
  ] as const)('refuses %s', async ([, at, key, value], { expect }) => {
    expect(await run('validate', changed(at, key, value))).toMatchObject(
      returned({ rules: expect.arrayContaining(['W1']) }),
    )
  })

  it('accepts a dependency that brings in itself', async ({ expect }) => {
    const doc = changed(3, 'dependsOn', [3])
    expect(await run('validate', doc)).toMatchObject(rules())
    expect(await run('compose', doc)).toMatchObject(
      returned({ rules: [], text: canonicalJson(doc) }),
    )
  })

  // A reader may rely on W10 without checking it; composing renumbers.
  it('composes a document whose references point forward', async ({
    expect,
  }) => {
    const doc = base()
    doc[3] = { type: 'dependency', package: 1, dependsOn: [4] }
    doc[4] = { type: 'dependency', package: 2 }
    doc[5] = { type: 'dependencyGroup', name: 'main', direct: [3] }
    expect(await run('validate', doc)).toMatchObject(rules('W10'))
    expect(await run('compose', doc)).toMatchObject(
      returned({ rules: [], text: canonicalJson(base()) }),
    )
  })

  it.for([
    ['repeated set entries', 4, 'dependsOn', [3, 3], 'W4'],
    ['set entries out of order', 9, 'members', [6, 8, 7], undefined],
    ['repeated ordered entries', 9, 'members', [6, 7, 7], 'W4'],
    ['an empty list', 5, 'direct', [], 'W5'],
    ['an empty list it does not know', 2, 'extra', [], undefined],
    ['a root that is no member', 9, 'members', [7, 8], 'W3'],
    ['a producer with no workspace', 10, 'workspaces', undefined, 'W14'],
    ['a dependency of both forms', 3, 'member', 6, 'W2'],
    ['a dependency of neither form', 3, 'package', undefined, 'W2'],
  ] as const)('reports %s', async ([, at, key, value, rule], { expect }) => {
    const outcome = await run('validate', changed(at, key, value))
    expect(outcome).toMatchObject(
      rule === undefined
        ? rules()
        : returned({ rules: expect.arrayContaining([rule]) }),
    )
  })

  it('reports two groups of one name in a member', async ({ expect }) => {
    expect(await run('validate', twoMains())).toMatchObject(rules('W3d'))
  })

  it('reports two members of one key in a workspace', async ({ expect }) => {
    expect(await run('validate', changed(8, 'key', 'lib'))).toMatchObject(
      returned({ rules: expect.arrayContaining(['W3c']) }),
    )
  })

  it.for([
    ['a replacement to itself', [{ from: 6, to: 6 }]],
    ['a replacement across packages', [{ from: 5, to: 6 }]],
    [
      "a replacement whose to is another one's from",
      [
        { from: 6, to: 7 },
        { from: 7, to: 6 },
      ],
    ],
  ] as const)('reports %s', async ([, ends], { expect }) => {
    // Dependencies 6 and 7 are two of alpha@2.
    let doc = inserted(base(), 3, { type: 'package', id: 'alpha@2' })
    doc = inserted(doc, 6, { type: 'dependency', package: 3, dependsOn: [4] })
    doc = inserted(doc, 6, { type: 'dependency', package: 3 })
    const replacements = ends.map((end, at) => 8 + at)
    for (const end of ends) {
      doc = inserted(doc, 8, { type: 'replacement', ...end })
    }
    const group = 8 + ends.length
    doc[group] = { ...doc[group], replacements }
    expect(await run('validate', doc)).toMatchObject(
      returned({ rules: expect.arrayContaining(['W12']) }),
    )
  })

  it('reports a module dependency on a member of another workspace', async ({
    expect,
  }) => {
    expect(await run('validate', W3B)).toMatchObject(rules('W3b'))
  })

  // App's tree reaches lib's module dependency through a cycle; only the
  // second workspace lacks lib.
  it('reports a module dependency per workspace that reaches it', async ({
    expect,
  }) => {
    const doc: Doc = [
      MICRO_SBOM_HEADER,
      { type: 'package', id: 'alpha@1' },
      { type: 'dependency', member: 7 },
      { type: 'dependency', package: 1, dependsOn: [4] },
      { type: 'dependency', package: 1, dependsOn: [2, 3] },
      { type: 'dependencyGroup', name: 'main', direct: [3] },
      { type: 'member', key: 'app', dependencyGroups: [5] },
      { type: 'member', key: 'lib' },
      { type: 'member', key: 'tool' },
      { type: 'workspace', root: 6, members: [6, 7] },
      { type: 'workspace', root: 8, members: [8, 6] },
      { type: 'producer', tool: 'example', workspaces: [9, 10] },
    ]
    const problems = await validateMicroSBOM(doc, MICRO_SBOM_OVERLAYS)
    expect(problems.map(({ rule, at }) => ({ rule, at }))).toEqual([
      { rule: 'W3b', at: 10 },
    ])
  })

  it.for([
    ['a tree copied to state a difference below it', copiedTree()],
    ['an edge to a reading fewer groups have', lessUsual()],
    ['an unreached dependency a group reads', listed(5)],
    ['an unreached dependency a group reads through a replacement', listed(6)],
  ] as const)('reports %s', async ([, doc], { expect }) => {
    expect(await run('validate', doc)).toMatchObject(rules('W13'))
  })

  it('counts every group for the usual dependency', async ({ expect }) => {
    expect(await run('validate', lockfile())).toMatchObject(rules())
    const third = (doc: Doc) =>
      [
        ...doc.slice(0, 11),
        { type: 'dependencyGroup', name: 'main', direct: [6] },
        ...doc.slice(11, 13),
        { type: 'member', key: 'tool', dependencyGroups: [11] },
        { type: 'workspace', root: 12, members: [12, 13, 14] },
        { type: 'producer', tool: 'example', workspaces: [15] },
      ] satisfies Doc
    expect(await run('validate', third(lockfile()))).toMatchObject(rules('W13'))
    expect(await run('validate', third(lessUsual()))).toMatchObject(rules())
  })

  it('skips lockfile form when asked', async ({ expect }) => {
    const input = { text: JSON.stringify(copiedTree()), lockfileForm: false }
    expect(await run('validate', input)).toMatchObject(rules())
  })

  it('composes a document that breaks W13 into one that does too', async ({
    expect,
  }) => {
    expect(await run('compose', copiedTree())).toMatchObject(
      returned({ rules: ['W13'] }),
    )
  })

  it('reports records out of their block and a second header', async ({
    expect,
  }) => {
    const doc = base()
    const swapped = [...doc.slice(0, 5), doc[6], doc[5], ...doc.slice(7)]
    expect(await run('validate', swapped)).toMatchObject(
      returned({ rules: expect.arrayContaining(['W11']) }),
    )
    expect(await run('validate', [...doc, MICRO_SBOM_HEADER])).toMatchObject(
      returned({ rules: expect.arrayContaining(['W0']) }),
    )
  })

  it.for([
    ['an empty document', []],
    ['a document of no header', base().slice(1)],
    ['a header of an unknown version', [{ ...MICRO_SBOM_HEADER, version: 2 }]],
    ['a header of a version given as text', [{ ...MICRO_SBOM_HEADER, version: '1' }]],
    ['a header of no spec', [{ type: 'header' }]],
  ] as const)('refuses %s', async ([, doc], { expect }) => {
    const outcome = await run('validate', doc)
    expect(outcome).toMatchObject(returned({ rules: [expect.any(String)] }))
  })

  it('reports records equal to another', async ({ expect }) => {
    const doc = inserted(base(), 4, { type: 'dependency', package: 2 })
    expect(await run('validate', doc)).toMatchObject(
      returned({ rules: expect.arrayContaining(['W8']) }),
    )
  })

  it('reports records no producer reaches, and composing drops them', async ({
    expect,
  }) => {
    const doc = inserted(base(), 3, { type: 'package', id: 'stray@1' })
    expect(await run('validate', doc)).toMatchObject(rules('W7'))
    expect(await run('compose', doc)).toMatchObject(
      returned({ rules: [], text: canonicalJson(base()) }),
    )
  })

  // E3: a reader skips them, and positions keep counting them.
  it('reads around records of unknown types', async ({ expect }) => {
    const unknown = { type: 'example.extra', note: 1 }
    let doc = withRecords(
      definedAt({ at: [0, 1, 1], entries: [[FILE], [FILE], [FILE]] }),
    )
    for (const at of [12, 11, 7, 3, 1]) {
      doc = inserted(doc, at, unknown)
    }
    const written = withRecords(definedAt({ values: [[FILE]], column: '000' }))
    expect(await run('validate', doc)).toMatchObject(rules())
    expect(await run('compose', doc)).toMatchObject(
      returned({ rules: [], text: canonicalJson(written) }),
    )
  })

  it.for([null, 7, 'package', [], true])(
    'refuses a record that is %j, not an object',
    async (record, { expect }) => {
      const doc = [...base(), record]
      expect(await run('validate', doc)).toMatchObject(rules('E3'))
      for (const scenario of ['load', 'loadOverlays'] as const) {
        expect(await run(scenario, doc)).toMatchObject(
          threw('MicroSBOMRecordError', 'E3'),
        )
      }
    },
  )
})

describe.concurrent('claimed sizes', { timeout: 60_000 }, () => {
  it.for([
    [
      'far more subjects, sparse',
      { subjects: 2 ** 52, at: [0], entries: [[FILE]] },
    ],
    [
      'far more subjects, a column',
      { subjects: 2 ** 52, values: [[FILE]], column: '000' },
    ],
    [
      'far more subjects, in one run',
      { subjects: 2 ** 52, values: [[FILE]], column: '0', lengths: [2 ** 52] },
    ],
    [
      'a run past every number',
      { values: [[FILE]], column: '01', lengths: [3, 2 ** 53] },
    ],
    [
      'a gap past 2^32',
      { subjects: 2 ** 33, at: [2 ** 32], entries: [[FILE]] },
    ],
    ['a negative gap', { at: [-1], entries: [[FILE]] }],
    ['a negative count', { subjects: -1, at: [0], entries: [[FILE]] }],
    ['a fractional count', { subjects: 1.5, at: [0], entries: [[FILE]] }],
    ['a count as a string', { subjects: '3', at: [0], entries: [[FILE]] }],
    ['too few subjects', { subjects: 2, at: [0], entries: [[FILE]] }],
    ['too many subjects', { subjects: 4, at: [0], entries: [[FILE]] }],
  ] as const)('refuses %s', async ([, form], { expect }) => {
    const doc = withRecords(definedAt(form))
    const limits = { ms: 5000 }
    expect(await run('validate', doc, limits)).toMatchObject(rules('O2'))
    expect(await run('loadOverlays', doc, limits)).toMatchObject(
      threw('GraphOverlayError', 'O2'),
    )
  })

  it.for([
    [
      'a scope longer than any path',
      Array.from({ length: 1e6 }, () => PRODUCER),
    ],
    ['a scope over no subject', [1e300]],
    ['a scope of a string', ['__proto__']],
    ['a scope that is no list', PRODUCER],
  ] as const)('refuses %s', async ([, scope], { expect }) => {
    const doc = withRecords(definedAt({ scope, at: [0], entries: [[FILE]] }))
    expect(await run('validate', doc)).toMatchObject(rules('O1'))
    expect(await run('loadOverlays', doc)).toMatchObject(
      threw('GraphOverlayError', 'O1'),
    )
  })
})

describe.concurrent('overlay forms and bodies', { timeout: 60_000 }, () => {
  it.for([
    ['positions with runs', { at: [0], entries: [[FILE]], lengths: [1] }],
    ['entries with values', { at: [0], entries: [[FILE]], values: [[FILE]] }],
    [
      'a column with entries',
      { values: [[FILE]], column: '000', entries: [[FILE]] },
    ],
    ['a short column', { values: [[FILE]], column: '00' }],
    ['a long column', { values: [[FILE]], column: '0000' }],
    ['a symbol past no value', { values: [[FILE]], column: '002' }],
    ['a symbol that is no digit', { values: [[FILE]], column: '0-0' }],
    ['a symbol past ASCII', { values: [[FILE]], column: '0é0' }],
    ['a run of none', { values: [[FILE]], column: '01', lengths: [3, 0] }],
    [
      'two alike runs side by side',
      { values: [[FILE]], column: '00', lengths: [1, 2] },
    ],
    [
      'runs short of the count',
      { values: [[FILE]], column: '0', lengths: [2] },
    ],
    ['runs that are no list', { values: [[FILE]], column: '0', lengths: 'x' }],
    ['a repeated position', { at: [0, 0], entries: [[FILE], [FILE]] }],
    ['fewer entries than positions', { at: [0, 1], entries: [[FILE]] }],
    ['positions that are no list', { at: 'x', entries: [[FILE]] }],
    ['a column that is no string', { values: [[FILE]], column: true }],
    [
      'a sparse symbol past the values',
      { at: [0], values: [[FILE]], column: '1' },
    ],
    ['values that are no list', { values: 'x', column: '000' }],
    ['no form at all', {}],
    ['no positions', { at: [], entries: [] }],
    ['no values in a column', { values: [], column: '000' }],
    ['no values in a sparse form', { at: [0], values: [], column: '' }],
    ['no runs', { values: [[FILE]], column: '', lengths: [] }],
  ] as const)('refuses %s', async ([, form], { expect }) => {
    const doc = withRecords(definedAt(form))
    expect(await run('validate', doc)).toMatchObject(rules('O2'))
    expect(await run('loadOverlays', doc)).toMatchObject(
      threw('GraphOverlayError', 'O2'),
    )
  })

  it.for([
    ['a value its spec refuses', [[{ file: 5 }]], 'O3'],
    ['a repeatable value that is no list', [FILE], 'O3'],
    ['an empty list', [[]], 'O3'],
    ['a list out of order', [[{ file: 'b' }, { file: 'a' }]], 'O3'],
    ['a list with repeats', [[FILE, FILE]], 'O3'],
  ] as const)('refuses %s', async ([, entries, rule], { expect }) => {
    const doc = withRecords(definedAt({ at: [0], entries }))
    expect(await run('validate', doc)).toMatchObject(rules(rule))
    expect(await run('loadOverlays', doc)).toMatchObject(
      threw('GraphOverlayError', rule),
    )
  })

  const A = [{ file: 'a' }]
  const B = [{ file: 'b' }]
  it.for([
    ['a column of values out of order', { values: [B, A], column: '010' }],
    ['a column of repeated values', { values: [A, A], column: '010' }],
    [
      'sparse values out of order',
      { at: [0, 1], values: [B, A], column: '01' },
    ],
    ['repeated sparse values', { at: [0, 1], values: [A, A], column: '01' }],
  ] as const)('refuses %s', async ([, form], { expect }) => {
    const doc = withRecords(definedAt(form))
    expect(await run('validate', doc)).toMatchObject(rules('O3'))
    expect(await run('loadOverlays', doc)).toMatchObject(
      threw('GraphOverlayError', 'O3'),
    )
  })

  const BODY = 11
  const advisory = (value: unknown) => ({
    type: 'overlay',
    name: 'example.advisory',
    value,
  })
  // Both of the producer's packages reference these positions.
  const affects = (...positions: unknown[]) => ({
    type: 'overlay',
    name: 'example.affects',
    scope: [PRODUCER],
    subjects: 2,
    entries: [positions, positions],
  })

  it('reads values that reference a body', async ({ expect }) => {
    const doc = withRecords(advisory({ id: 'EX-1' }), affects(BODY))
    expect(await run('validate', doc)).toMatchObject(rules())
    expect(await run('compose', doc)).toMatchObject(
      returned({ rules: [], text: canonicalJson(doc) }),
    )
  })

  it.for([
    ['a record that is no body', [4], 'O4'],
    ['a body of another name', [BODY + 1], 'O4'],
    ['a position past the end', [1e6], 'O4'],
    ['a negative position', [-1], 'O3'],
    ['a fractional position', [1.5], 'O3'],
  ] as const)(
    'refuses a reference to %s',
    async ([, positions, rule], { expect }) => {
      const doc = withRecords(
        advisory({ id: 'EX-1' }),
        { type: 'overlay', name: 'example.other', value: { id: 'EX-2' } },
        affects(...positions),
      )
      expect(await run('validate', doc)).toMatchObject(rules(rule))
      expect(await run('loadOverlays', doc)).toMatchObject(
        threw('GraphOverlayError', rule),
      )
    },
  )

  it('refuses a body its spec refuses', async ({ expect }) => {
    const doc = withRecords(advisory('not an object'), affects(BODY))
    expect(await run('validate', doc)).toMatchObject(rules('O3'))
    expect(await run('loadOverlays', doc)).toMatchObject(
      threw('GraphOverlayError', 'O3'),
    )
  })

  it.for([
    ['a body with a subject count', [{ ...advisory({}), subjects: 1 }], 'O2'],
    [
      'a body with no value',
      [{ type: 'overlay', name: 'example.advisory' }],
      'O3',
    ],
    [
      'a body of a scoped overlay',
      [{ type: 'overlay', name: 'definedAt', value: FILE }],
      'O1',
    ],
    [
      'a scoped record of a body overlay',
      [
        {
          ...definedAt({ at: [0], entries: [[FILE]] }),
          name: 'example.advisory',
        },
      ],
      'O1',
    ],
    [
      'two records of one scope',
      [
        definedAt({ at: [0], entries: [[FILE]] }),
        definedAt({ at: [1], entries: [[FILE]] }),
      ],
      'O1',
    ],
    [
      'a record under the scope of another',
      [
        definedAt({ at: [0], entries: [[FILE]] }),
        {
          ...definedAt({ at: [0], entries: [[FILE]] }),
          scope: [PRODUCER],
          subjects: 3,
        },
      ],
      'O1',
    ],
    [
      'a body after a scoped record',
      [definedAt({ at: [0], entries: [[FILE]] }), advisory({})],
      'W11',
    ],
  ] as const)('reports %s', async ([, records, rule], { expect }) => {
    expect(await run('validate', withRecords(...records))).toMatchObject(
      rules(rule),
    )
  })

  it('takes a body whose value names another body as plain data', async ({
    expect,
  }) => {
    const doc = withRecords(
      advisory({ see: BODY + 1 }),
      advisory({ id: 'EX-2' }),
      affects(BODY),
    )
    expect(await run('validate', doc)).toMatchObject(rules())
    const written = canonicalJson([
      ...base(),
      advisory({ see: BODY + 1 }),
      affects(BODY),
    ])
    expect(await run('compose', doc)).toMatchObject(
      returned({ rules: [], text: written }),
    )
  })

  it.for(['constructor', '__proto__', 'toString', 'hasOwnProperty'])(
    'skips records of the unregistered name %s',
    async (name, { expect }) => {
      const doc = withRecords(
        { type: 'overlay', name, value: 1 },
        { type: 'overlay', name, scope: 'x', subjects: -1 },
      )
      expect(await run('validate', doc)).toMatchObject(rules())
      expect(await run('compose', doc)).toMatchObject(
        returned({ rules: [], text: canonicalJson(base()) }),
      )
    },
  )
})

// A document of `records` written after the base, as JSON text.
function textWith(...records: string[]): string {
  return `${JSON.stringify(base()).slice(0, -1)},${records.join(',')}]`
}

describe.concurrent('hostile values', { timeout: 60_000 }, () => {
  const deep = (depth: number) =>
    `${'{"a":'.repeat(depth)}1${'}'.repeat(depth)}`

  const body = (value: string) =>
    textWith(
      `{"type":"overlay","name":"example.advisory","value":${value}}`,
      JSON.stringify({
        type: 'overlay',
        name: 'example.affects',
        scope: [PRODUCER],
        subjects: 2,
        at: [0, 1],
        entries: [[11], [11]],
      }),
    )

  // A repeatable subject's value as read is the list of its values.
  it('reads a body as deep as a repeatable value lets it nest', async ({ expect }) => {
    const text = body(deep(GRAPH_MAX_VALUE_DEPTH - 1))
    expect(await run('validate', { text })).toMatchObject(rules())
    expect(await run('canonical', { text })).toMatchObject({ kind: 'returned' })
    expect(await run('compose', { text })).toMatchObject(
      returned({ rules: [] }),
    )
  })

  it('refuses a body nesting deeper than its value lets it', async ({ expect }) => {
    const text = body(deep(GRAPH_MAX_VALUE_DEPTH))
    expect(await run('validate', { text })).toMatchObject(rules('O3'))
  })

  it('refuses a document nested far past the call stack', async ({ expect }) => {
    const text = textWith(
      `{"type":"overlay","name":"producer","scope":[],"subjects":1,"at":[0],"entries":[${deep(200_000)}]}`,
    )
    expect(await run('validate', { text })).toMatchObject({
      kind: 'threw',
      error: 'GraphTextError',
      message: `Document text: nests deeper than ${GRAPH_MAX_DEPTH}`,
    })
  })

  it('keeps __proto__ and constructor as plain names', async ({ expect }) => {
    const text = textWith(
      '{"type":"overlay","name":"environment","scope":[10],"subjects":1,"at":[0],"entries":[{"__proto__":"1.0","constructor":"2.0"}]}',
    )
    const outcome = await run('compose', { text })
    expect(outcome).toMatchObject(returned({ rules: [] }))
    expect(JSON.stringify(outcome)).toContain(
      String.raw`{\"__proto__\":\"1.0\",\"constructor\":\"2.0\"}`,
    )
    const inRecord = JSON.stringify(base()).replace(
      '{"type":"package","id":"alpha@1"}',
      '{"type":"package","id":"alpha@1","__proto__":{"id":"other"}}',
    )
    expect(await run('compose', { text: inRecord })).toMatchObject(
      returned({ rules: [], text: canonicalJson(base()) }),
    )
    const named = changed(6, 'key', '__proto__')
    named[2] = { type: 'package', id: 'constructor' }
    expect(await run('compose', named)).toMatchObject(
      returned({ rules: [], text: canonicalJson(named) }),
    )
  })

  it('orders pairs by code unit', async ({ expect }) => {
    const doc = base()
    doc[1] = { type: 'package', id: '\ufffd' }
    doc[2] = { type: 'package', id: '😀' }
    const sorted = base()
    sorted[1] = { type: 'package', id: '😀' }
    sorted[2] = { type: 'package', id: '\ufffd' }
    sorted[3] = { type: 'dependency', package: 1 }
    sorted[4] = { type: 'dependency', package: 2, dependsOn: [3] }
    expect(await run('compose', doc)).toMatchObject(
      returned({ rules: [], text: canonicalJson(sorted) }),
    )
  })

  it.for([
    ['a lone surrogate', changed(1, 'id', '\ud800'), 'has a lone surrogate'],
    ['a noncharacter', changed(1, 'id', '\uffff'), 'has noncharacter U+FFFF'],
    [
      'a noncharacter in a name',
      changed(1, '\ufdd0', 1),
      'has noncharacter U+FDD0',
    ],
    [
      'a number past binary64',
      { text: textWith('{"type":"example.extra","n":-1e400}') },
      "has a number beyond binary64's range",
    ],
  ] as const)(
    'refuses a document with %s',
    async ([, doc, message], { expect }) => {
      const refused = {
        kind: 'threw',
        error: 'GraphTextError',
        message: `Document text: ${message}`,
      }
      const readers = [
        'validate',
        'load',
        'addDocument',
        'loadOverlays',
        'compose',
      ] as const
      for (const scenario of readers) {
        expect(await run(scenario, doc), scenario).toMatchObject(refused)
      }
    },
  )

  it('reads strings of millions of characters', async ({ expect }) => {
    const doc = changed(1, 'id', 'x'.repeat(4_000_000))
    expect(await run('validate', doc)).toMatchObject(rules())
    expect(await run('compose', doc)).toMatchObject(returned({ rules: [] }))
  })

  it('writes numbers in one spelling', async ({ expect }) => {
    const doc = withRecords(
      definedAt({ at: [0], entries: [[{ file: 'f', start: -0, end: 1e21 }]] }),
    )
    expect(await run('validate', doc)).toMatchObject(rules())
    const outcome = await run('compose', doc)
    expect(outcome).toMatchObject(returned({ rules: [] }))
    expect(JSON.stringify(outcome)).toContain(String.raw`\"end\":1e+21,`)
    expect(JSON.stringify(outcome)).toContain(String.raw`\"start\":0}`)
  })
})

// One at a time, so each time limit measures the code, not its neighbours.
describe('graphs that blow up', { timeout: 120_000 }, () => {
  const limits = { ms: 30_000 }

  // Composing holds two loaded copies, the composed one and what it writes.
  it('reads a chain far deeper than the call stack', async ({ expect }) => {
    const input = { shape: 'chain', n: 100_000 }
    expect(await run('validate', input, limits)).toMatchObject(rules())
    expect(
      await run('compose', input, { ...limits, heapMb: 1024 }),
    ).toMatchObject(returned({ rules: [] }))
  })

  it('shares a long cycle down to its two packages', async ({ expect }) => {
    const input = { shape: 'ring', n: 100_000 }
    expect(await run('validate', input, limits)).toMatchObject(rules('W8'))
    expect(await run('compose', input, limits)).toMatchObject(
      returned({ rules: [], nodes: 8 }),
    )
  })

  it('shares a cycle that brings in a cycle alike to it', async ({
    expect,
  }) => {
    expect(
      await run('compose', { shape: 'cliqueIntoClique', n: 5 }),
    ).toMatchObject(returned({ rules: [], nodes: 14 }))
    expect(
      await run(
        'compose',
        { shape: 'cliqueIntoClique', n: 1200 },
        { ms: 15_000 },
      ),
    ).toMatchObject(returned({ rules: [], nodes: 2404 }))
  })

  it.for(['sharedMember', 'sharedTree', 'distinctModules'])(
    'checks W3b on %s in time near the size of the document',
    async (shape, { expect }) => {
      const input = { shape, n: 20_000 }
      expect(
        await run('compose', { ...input, check: false }, { ms: 10_000 }),
      ).toMatchObject(returned({}))
      expect(await run('addDocument', input, { ms: 5000 })).toMatchObject(
        returned({}),
      )
    },
  )

  it('validates distinctModules in time near the size of the document', async ({
    expect,
  }) => {
    const input = { shape: 'distinctModules', n: 20_000 }
    expect(await run('validate', input, { ms: 15_000 })).toMatchObject(rules())
  })

  it('validates 5,000 projects', async ({ expect }) => {
    const input = { shape: 'projects', n: 5000 }
    expect(await run('validate', input)).toMatchObject(rules())
  })

  it.for(['sharedMember', 'sharedTree'])(
    'validates %s without lockfile form in time near the size of the document',
    async (shape, { expect }) => {
      const input = { shape, n: 20_000, lockfileForm: false }
      expect(await run('validate', input, { ms: 5000 })).toMatchObject(rules())
    },
  )

  // Every workspace's tree is all n dependencies, so W13 reads n² of them.
  it.for(['sharedMember', 'sharedTree'])(
    'checks W13 on %s in time near the size of its trees',
    async (shape, { expect }) => {
      expect(
        await run('validate', { shape, n: 1000 }, { ms: 15_000 }),
      ).toMatchObject(rules())
      expect(await run('compose', { shape, n: 200 })).toMatchObject(
        returned({ rules: [] }),
      )
    },
  )

  it('walks a graph of 2^40 paths once per dependency', async ({ expect }) => {
    const input = { shape: 'layers', n: 40 }
    expect(await run('validate', input, limits)).toMatchObject(rules())
    expect(await run('compose', input, limits)).toMatchObject(
      returned({ rules: [] }),
    )
  })
})

describe.concurrent('random documents', { timeout: 120_000 }, () => {
  it.for([1, 2, 3, 4])(
    'the builder writes documents that validate and compose, seed %i',
    async (seed, { expect }) => {
      expect(
        await run('builderProperties', { seed, runs: 150 }, { ms: 60_000 }),
      ).toMatchObject(returned([]))
    },
  )
})

describe('documents built in memory', () => {
  it.for([Number.NaN, undefined, () => 1])(
    'reports values JSON cannot hold, such as %s',
    async value => {
      const doc = withRecords(definedAt({ values: [value], column: '000' }))
      const problems = await validateMicroSBOM(doc, MICRO_SBOM_OVERLAYS)
      expect(problems.map(({ rule }) => rule)).toEqual(['O3'])
    },
  )
})

describe('registries', () => {
  const location = MICRO_SBOM_OVERLAYS.definedAt

  it('refuses a reference to a name with no bodies', () => {
    expect(() =>
      defineGraphOverlayRegistry({
        affects: { ...location, value: { type: 'shared', name: 'missing', value: { type: 'json' } } },
      }),
    ).toThrow('holds no bodies')
    expect(() =>
      defineGraphOverlayRegistry({
        located: location,
        affects: { ...location, value: { type: 'shared', name: 'located', value: { type: 'json' } } },
      }),
    ).toThrow('holds no bodies')
  })

  it('reads overlays named like object members', async () => {
    const registry = defineGraphOverlayRegistry({
      ['__proto__']: location,
      constructor: location,
      hasOwnProperty: location,
    })
    const doc = withRecords(
      ...['__proto__', 'constructor', 'hasOwnProperty'].map(name => ({
        ...definedAt({ at: [0], entries: [[FILE]] }),
        name,
      })),
    )
    expect(await validateMicroSBOM(doc, registry)).toEqual([])
    const refused = withRecords({
      ...definedAt({ at: [0], entries: [['x']] }),
      name: '__proto__',
    })
    expect(await validateMicroSBOM(refused, registry)).toMatchObject([
      { rule: 'O3' },
    ])
  })
})

describe.concurrent('loading', { timeout: 60_000 }, () => {
  const swapped = () => {
    const doc = base()
    return [...doc.slice(0, 5), doc[6], doc[5], ...doc.slice(7)]
  }
  it.for([
    ['a reference to no record', changed(4, 'package', 1e300), 'W1'],
    ['a reference to the wrong type', changed(4, 'package', 3), 'W1'],
    ['a negative reference', changed(9, 'root', -1), 'W1'],
    ['a fractional reference', changed(9, 'members', [6, 7.5]), 'W1'],
    ['an identity of the wrong type', changed(1, 'id', 5), 'W1'],
    ['a dependency of both forms', changed(3, 'member', 6), 'W2'],
    ['a root that is no member', changed(9, 'members', [7, 8]), 'W3'],
    [
      'two members of one key',
      changed(8, 'key', 'lib').map((record, at) =>
        at === 8 ? { ...record, dependencyGroups: [5] } : record,
      ),
      'W3c',
    ],
    ['two groups of one name in a member', twoMains(), 'W3d'],
    ['repeated set entries', changed(4, 'dependsOn', [3, 3]), 'W4'],
    ['an empty set', changed(4, 'dependsOn', []), 'W5'],
    ['an empty ordered list', changed(5, 'direct', []), 'W5'],
    ['an empty list of members', changed(9, 'members', []), 'W5'],
    ['a module dependency on a member of another workspace', W3B, 'W3b'],
    [
      'a producer with no workspace',
      changed(10, 'workspaces', undefined),
      'W14',
    ],
    ['records out of their block', swapped(), 'W11'],
    [
      'a record repeating another',
      inserted(base(), 2, { type: 'package', id: 'alpha@1' }),
      'W8',
    ],
    ['no header', base().slice(1), 'W0'],
    [
      'a header of another spec',
      [{ ...MICRO_SBOM_HEADER, spec: 'example' }],
      'W0',
    ],
    [
      'a header of the unreleased versioned spec',
      [{ type: 'header', spec: 'micro-sbom-v1' }],
      'W0',
    ],
    [
      'a header that names its spec as a format',
      [{ type: 'header', format: 'micro-sbom', version: 1 }],
      'W0',
    ],
    ['an unknown version', [{ ...MICRO_SBOM_HEADER, version: 2 }], 'E5'],
    ['a version that is no integer', [{ ...MICRO_SBOM_HEADER, version: 1.5 }], 'E5'],
    ['a version given as text', [{ ...MICRO_SBOM_HEADER, version: '1' }], 'E5'],
    ['a header of no version', [{ type: 'header', spec: 'micro-sbom' }], 'E5'],
    [
      'a body after a scoped record',
      withRecords(definedAt({ at: [0], entries: [[FILE]] }), {
        type: 'overlay',
        name: 'example.advisory',
        value: {},
      }),
      'W11',
    ],
  ] as const)('refuses %s with its rule', async ([, doc, rule], { expect }) => {
    expect(await run('loadOverlays', doc)).toMatchObject(
      threw('MicroSBOMRecordError', rule),
    )
  })

  it('refuses an empty list in a document added in any order', async ({
    expect,
  }) => {
    expect(await run('addDocument', base())).toMatchObject(
      returned({ size: 10 }),
    )
    expect(await run('addDocument', changed(4, 'dependsOn', []))).toMatchObject(
      threw('MicroSBOMRecordError', 'W5'),
    )
  })

  it('refuses to add two groups of one name in a member', async ({
    expect,
  }) => {
    expect(await run('addDocument', twoMains())).toMatchObject(
      threw('MicroSBOMRecordError', 'W3d'),
    )
  })

  it('adds a member that lists one group twice over', async ({ expect }) => {
    const doc = twoMains([4])
    expect(await run('validate', doc)).toMatchObject(rules('W3d', 'W8'))
    expect(await run('addDocument', doc)).toMatchObject(returned({ size: 10 }))
  })

  it('refuses to compose or add a module dependency on another workspace', async ({
    expect,
  }) => {
    for (const scenario of ['compose', 'addDocument'] as const) {
      expect(await run(scenario, W3B)).toMatchObject(
        threw('MicroSBOMRecordError', 'W3b'),
      )
    }
  })

  it.for([
    [
      'a column of a count past the string',
      { values: [1], column: '0' },
      2 ** 40,
    ],
    [
      'one run of a count past 2^31',
      { values: [1], column: '0', lengths: [2 ** 32] },
      2 ** 31,
    ],
    [
      'positions past the count',
      { at: [0, 2 ** 31], entries: [1, 1] },
      2 ** 31,
    ],
    ['no form', { at: [0] }, 1],
  ] as const)(
    'the form reader refuses %s',
    async ([, form, subjects], { expect }) => {
      expect(
        await run('readForm', { form, subjects, positions: [0] }, { ms: 5000 }),
      ).toMatchObject(threw('GraphOverlayError', 'O2'))
    },
  )

  it('the form reader reads a run of 2^31 subjects without a column of them', async ({
    expect,
  }) => {
    const form = { values: [1, 2], column: '01', lengths: [2 ** 31 - 1, 1] }
    expect(
      await run('readForm', {
        form,
        subjects: 2 ** 31,
        positions: [0, 2 ** 31 - 1],
      }),
    ).toMatchObject(returned([1, 2]))
  })

  it('the form reader reads a position past 2^32 at its subject', async ({
    expect,
  }) => {
    const form = { at: [2 ** 32], entries: ['far'] }
    expect(
      await run('readForm', {
        form,
        subjects: 2 ** 33,
        positions: [0, 2 ** 32],
      }),
    ).toMatchObject(returned([null, 'far']))
  })

  it.for([1, 2, 3, 4])(
    'refuses broken documents only with typed errors, seed %i',
    async (seed, { expect }) => {
      expect(
        await run('readerMutations', { seed, runs: 400 }, { ms: 60_000 }),
      ).toMatchObject(returned({ odd: [] }))
    },
  )
})

// One at a time, so each time limit measures the code, not its neighbours.
describe('shared bodies', { timeout: 120_000 }, () => {
  // The document holds the body once; a reader holding it once per subject
  // holds `n` copies, far past its heap limit.
  const input = { shape: 'sharedBody', n: 20_000, chars: 2_000_000 }
  const limits = { ms: 30_000, heapMb: 256 }

  it('are read once however many subjects reference them', async ({
    expect,
  }) => {
    expect(await run('validate', input, limits)).toMatchObject(rules())
    expect(await run('loadOverlays', input, limits)).toMatchObject(
      returned({ names: ['example.label'] }),
    )
  })

  it('are written once when copies of them are composed', async ({
    expect,
  }) => {
    expect(
      await run('compose', { ...input, times: 8 }, { ...limits, heapMb: 512 }),
    ).toMatchObject(returned({ rules: [] }))
  })
})

// One at a time, so each time limit measures the code, not its neighbours.
describe('subjects many paths share', { timeout: 120_000 }, () => {
  it('cost a reader one walk of a group many members share', async ({
    expect,
  }) => {
    expect(
      await run(
        'loadOverlays',
        { shape: 'sharedGroup', n: 20_000 },
        { ms: 10_000, heapMb: 128 },
      ),
    ).toMatchObject(returned({ names: ['example.note'] }))
  })

  it('cost a reader one walk of each distinct group', async ({ expect }) => {
    expect(
      await run(
        'loadOverlays',
        { shape: 'distinctReplacements', n: 2_500 },
        { ms: 10_000, heapMb: 192 },
      ),
    ).toMatchObject(returned({ names: ['example.note'] }))
  })

  it("stop a reader at the host's tree budget", async ({ expect }) => {
    expect(
      await run(
        'loadOverlays',
        { shape: 'distinctReplacements', n: 20_000, treeBudget: 1_000_000 },
        { ms: 10_000, heapMb: 192 },
      ),
    ).toMatchObject({ kind: 'threw', error: 'GraphBudgetError' })
  })
})
