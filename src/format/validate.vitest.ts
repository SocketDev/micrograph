import { describe, expect, it } from 'vitest'

import { MICRO_SBOM_HEADER, isObject } from './document.js'
import { MICRO_SBOM_OVERLAYS } from '../overlay/overlay-registry.js'
import { MicroSBOMOverlays } from '../overlay/overlay.js'
import {
  FAILUREACCESS,
  GUAVA,
  MODULE_A,
  newStore,
  reactor,
  reactorRecords,
} from '../testing/test-utils.js'
import { declaredIn } from '../testing/test-declarations.js'
import { validateMicroSBOM } from './validate.js'

import type { MicroSBOM } from './document.js'
import type { GraphOverlayRegistry } from '../overlay/overlay-registry.js'
import type { MicroSBOMRule } from './validate.js'

function withRecord(
  doc: readonly unknown[],
  at: number,
  record: unknown,
): unknown[] {
  const changed = [...doc]
  changed[at] = record
  return changed
}

async function rulesBroken(doc: readonly unknown[]): Promise<MicroSBOMRule[]> {
  return [
    ...new Set(
      (await validateMicroSBOM(doc, MICRO_SBOM_OVERLAYS)).map(({ rule }) => rule),
    ),
  ]
}

function check(doc: readonly unknown[]) {
  return validateMicroSBOM(doc, MICRO_SBOM_OVERLAYS)
}

// A workspace whose members a and b depend on each other as modules.
function mutualRecords(source: string): MicroSBOM {
  return [
    MICRO_SBOM_HEADER,
    { type: 'dependency', member: 6 },
    { type: 'dependency', member: 5 },
    { type: 'dependencyGroup', name: 'main', direct: [1] },
    { type: 'dependencyGroup', name: 'main', direct: [2] },
    { type: 'member', key: 'a', dependencyGroups: [3] },
    { type: 'member', key: 'b', dependencyGroups: [4] },
    { type: 'workspace', root: 5, members: [5, 6] },
    { type: 'producer', tool: 'maven', source, workspaces: [7] },
  ]
}

describe('validateMicroSBOM', () => {
  it('accepts the reactor of the spec', async () => {
    expect(await check(reactorRecords())).toEqual([])
  })

  // §1's edge kinds leave no cycle W6 forbids: every other edge leads to a
  // kind nearer package and file.
  it('accepts cycles through member edges', async () => {
    expect(await check(mutualRecords('a/pom.xml'))).toEqual([])
  })

  it('accepts cycles through dependsOn', async () => {
    const doc = withRecord(
      withRecord(reactorRecords(), 4, {
        type: 'dependency',
        package: 1,
        dependsOn: [5],
      }),
      5,
      { type: 'dependency', package: 2, dependsOn: [4] },
    )
    expect(await check(doc)).toEqual([])
  })

  it.for<{
    rule: MicroSBOMRule
    title: string
    broken: (doc: MicroSBOM) => unknown[]
  }>([
    {
      rule: 'W1',
      title: 'an index past its table',
      broken: doc =>
        withRecord(doc, 5, { type: 'dependency', package: 2, dependsOn: [11] }),
    },
    {
      rule: 'W3',
      title: 'a root that is not a member',
      broken: doc =>
        withRecord(doc, 13, { type: 'workspace', root: 12, members: [10, 11] }),
    },
    {
      rule: 'W14',
      title: 'a producer with no workspace',
      broken: doc => [...doc, { type: 'producer', tool: 'gradle', workspaces: [] }],
    },
    {
      rule: 'W3c',
      title: 'two members of one key in a workspace',
      broken: doc =>
        withRecord(doc, 12, {
          type: 'member',
          key: 'org.example:a',
          dependencyGroups: [9],
        }),
    },
    {
      rule: 'W4',
      title: 'a set out of order',
      broken: doc =>
        withRecord(doc, 5, { type: 'dependency', package: 2, dependsOn: [6, 4] }),
    },
    {
      rule: 'W4',
      title: 'an ordered list with a repeat',
      broken: doc =>
        withRecord(doc, 13, {
          type: 'workspace',
          root: 10,
          members: [10, 11, 12, 11],
        }),
    },
    {
      rule: 'W5',
      title: 'an empty edge list',
      broken: doc =>
        withRecord(doc, 10, {
          type: 'member',
          key: 'org.example:parent',
          dependencyGroups: [],
        }),
    },
    {
      rule: 'W5',
      title: 'an empty direct',
      broken: doc =>
        withRecord(doc, 7, { type: 'dependencyGroup', name: 'main', direct: [] }),
    },
    {
      rule: 'W7',
      title: 'a node no start reaches',
      broken: doc => [
        ...doc.slice(0, 13),
        { type: 'member', key: 'org.example:c' },
        { type: 'workspace', root: 10, members: [10, 11, 12] },
        { type: 'producer', tool: 'maven', source: 'pom.xml', workspaces: [14] },
      ],
    },
    {
      rule: 'W8',
      title: 'two equal nodes',
      broken: doc => [
        ...doc.slice(0, 6),
        { type: 'dependency', member: 12 },
        ...doc.slice(7, 10),
        { type: 'dependencyGroup', name: 'main', direct: [5] },
        { type: 'member', key: 'org.example:parent' },
        { type: 'member', key: 'org.example:a', package: 3, dependencyGroups: [10, 8] },
        { type: 'member', key: 'org.example:b', dependencyGroups: [9] },
        { type: 'workspace', root: 11, members: [11, 12, 13] },
        { type: 'producer', tool: 'maven', source: 'pom.xml', workspaces: [14] },
      ],
    },
    {
      rule: 'W8',
      title: 'two packages of one id',
      broken: () => [
        MICRO_SBOM_HEADER,
        { type: 'package', id: FAILUREACCESS },
        { type: 'package', id: GUAVA },
        { type: 'package', id: MODULE_A },
        { type: 'package', id: GUAVA },
        { type: 'dependency', package: 1 },
        { type: 'dependency', package: 2, dependsOn: [5] },
        { type: 'dependency', member: 13 },
        { type: 'dependency', package: 4 },
        { type: 'dependencyGroup', name: 'main', direct: [6] },
        { type: 'dependencyGroup', name: 'test', direct: [6] },
        { type: 'dependencyGroup', name: 'main', direct: [6, 7] },
        { type: 'member', key: 'org.example:parent' },
        { type: 'member', key: 'org.example:a', package: 3, dependencyGroups: [9, 10] },
        { type: 'member', key: 'org.example:b', dependencyGroups: [11] },
        { type: 'workspace', root: 12, members: [12, 13, 14], unreached: [8] },
        { type: 'producer', tool: 'maven', source: 'pom.xml', workspaces: [15] },
      ],
    },
    {
      rule: 'W12',
      title: 'a replacement between two packages',
      broken: doc => [
        ...doc.slice(0, 6),
        { type: 'dependency', member: 12 },
        { type: 'replacement', from: 4, to: 5 },
        { type: 'dependencyGroup', name: 'main', direct: [5], replacements: [7] },
        { type: 'dependencyGroup', name: 'test', direct: [5] },
        { type: 'dependencyGroup', name: 'main', direct: [5, 6] },
        { type: 'member', key: 'org.example:parent' },
        { type: 'member', key: 'org.example:a', package: 3, dependencyGroups: [8, 9] },
        { type: 'member', key: 'org.example:b', dependencyGroups: [10] },
        { type: 'workspace', root: 11, members: [11, 12, 13] },
        { type: 'producer', tool: 'maven', source: 'pom.xml', workspaces: [14] },
      ],
    },
    {
      rule: 'W3b',
      title: 'a module dependency on a member of another workspace',
      broken: doc => [
        ...doc.slice(0, 6),
        { type: 'dependency', member: 13 },
        { type: 'dependency', member: 13 },
        { type: 'dependencyGroup', name: 'main', direct: [5] },
        { type: 'dependencyGroup', name: 'test', direct: [5] },
        { type: 'dependencyGroup', name: 'main', direct: [5, 6] },
        { type: 'dependencyGroup', name: 'main', direct: [7] },
        { type: 'member', key: 'org.example:parent' },
        { type: 'member', key: 'org.example:a', package: 3, dependencyGroups: [8, 9] },
        { type: 'member', key: 'org.example:b', dependencyGroups: [10] },
        { type: 'member', key: 'org.example:d', dependencyGroups: [11] },
        { type: 'workspace', root: 12, members: [12, 13, 14] },
        { type: 'workspace', root: 15, members: [15] },
        { type: 'producer', tool: 'maven', source: 'pom.xml', workspaces: [16, 17] },
      ],
    },
  ])('reports $title as $rule', async ({ rule, broken }) => {
    expect(await rulesBroken(broken(reactorRecords()))).toContain(rule)
  })

  it('reports a dependency of both forms as W2', async () => {
    const both: Record<string, unknown> = { type: 'dependency', package: 1, member: 8 }
    const broken: unknown[] = withRecord(reactorRecords(), 4, both)
    expect(
      (await validateMicroSBOM(broken, MICRO_SBOM_OVERLAYS)).map(({ rule }) => rule),
    ).toContain('W2')
  })

  it('reports incomplete without unresolved, a flag other than true, or a flagged module dependency as W2', async () => {
    const records = (dependency: object, group: object): unknown[] => [
      MICRO_SBOM_HEADER,
      { type: 'package', id: 'a' },
      { type: 'dependency', package: 1, ...dependency },
      { type: 'dependencyGroup', name: 'main', direct: [2], ...group },
      { type: 'member', key: 'app', dependencyGroups: [3] },
      { type: 'workspace', root: 4, members: [4] },
      { type: 'producer', tool: 't', workspaces: [5] },
    ]
    const w2 = async (doc: unknown[]) =>
      (await check(doc)).filter(({ rule }) => rule === 'W2').map(({ detail }) => detail)
    expect(await w2(records({ incomplete: true }, { unresolved: false }))).toEqual([
      'W2: record 2 is incomplete only when unresolved too',
      'W2: record 3 has unresolved other than true',
    ])
    expect(await w2(records({ unresolved: true, incomplete: true, dependsOn: [] }, { unresolved: true, incomplete: true }))).toEqual([])
    const flaggedModule = records({}, {})
    flaggedModule[2] = { type: 'dependency', member: 4, unresolved: true }
    expect(await w2(flaggedModule)).toEqual(['W2: record 2 is unresolved only as a package dependency'])
  })

  it('reports a document that is no array as W0', async () => {
    const parsed = JSON.parse(JSON.stringify({ header: MICRO_SBOM_HEADER }))
    expect(await validateMicroSBOM(parsed, MICRO_SBOM_OVERLAYS)).toEqual([
      { rule: 'W0', at: 0, detail: 'the document is no array of records' },
    ])
    await expect(
      MicroSBOMOverlays.load(parsed, (id: string) => id, MICRO_SBOM_OVERLAYS),
    ).rejects.toMatchObject({ rule: 'W0' })
  })

  it('reports a second header, none or another spec as W0, another version as E5', async () => {
    const doc = reactorRecords()
    expect(
      await rulesBroken([MICRO_SBOM_HEADER, ...doc]),
    ).toContain('W0')
    expect(await rulesBroken(doc.slice(1))).toEqual(['W0'])
    const bare: object = Object.create(null)
    for (const [header, rule] of [
      [{ type: 'header', spec: 'micro-sbom-v1' }, 'W0'],
      [{ ...MICRO_SBOM_HEADER, spec: 'other' }, 'W0'],
      [{ ...MICRO_SBOM_HEADER, version: 2 }, 'E5'],
      [{ type: 'header', spec: 'micro-sbom' }, 'E5'],
      [{ ...MICRO_SBOM_HEADER, version: Symbol('1') }, 'E5'],
      [{ ...MICRO_SBOM_HEADER, version: bare }, 'E5'],
    ] as const) {
      const other: unknown[] = withRecord(doc, 0, header)
      expect(await validateMicroSBOM(other, MICRO_SBOM_OVERLAYS)).toMatchObject([
        { rule, at: 0 },
      ])
    }
  })

  it('reports a record out of its block as W11', async () => {
    const [header, first, ...rest] = reactorRecords()
    expect(await rulesBroken([header, ...rest, first])).toContain('W11')
  })

  it('reports a reference to a later record as W10, but for the two edges that may', async () => {
    expect(await check(mutualRecords('.'))).toEqual([])
    const doc: MicroSBOM = [
      MICRO_SBOM_HEADER,
      { type: 'package', id: 'pkg:npm/a' },
      { type: 'package', id: 'pkg:npm/b' },
      { type: 'dependency', package: 1, dependsOn: [4] },
      { type: 'dependency', package: 2 },
      { type: 'dependencyGroup', name: 'main', direct: [3] },
      { type: 'member', key: 'm', dependencyGroups: [5] },
      { type: 'workspace', root: 6, members: [6] },
      { type: 'producer', tool: 'npm', workspaces: [7] },
    ]
    expect(await rulesBroken(doc)).toEqual(['W10'])
  })
})

type Flag = true

const FLAGGED: GraphOverlayRegistry<{ flag: Flag; locations: { file: string } }> = {
  flag: {
    subject: 'group',
    repeatable: false,
    value: { type: 'json' },
    isValue: (value: unknown): value is Flag => value === true,
  },
  locations: {
    subject: 'member',
    repeatable: true,
    value: { type: 'json' },
    isValue: (value: unknown): value is { file: string } =>
      typeof value === 'object' && value !== null && 'file' in value,
  },
}

async function withOverlays(): Promise<MicroSBOM> {
  const { store } = reactor(newStore())
  const overlays = new MicroSBOMOverlays(store, FLAGGED)
  const numbering = await store.numbering()
  const [producer = -1] = numbering.table('producer')
  const [workspace = -1] = numbering.table('workspace')
  for (const member of numbering.table('member')) {
    overlays.set('locations', [producer, workspace, member], { file: 'pom.xml' })
    const read = store.readStored(member)
    for (const group of read.kind === 'member' ? (read.dependencyGroups ?? []) : []) {
      overlays.set('flag', [producer, workspace, member, group], true)
    }
  }
  return overlays.document()
}

describe('validateMicroSBOM on overlays', () => {
  it('accepts the overlays a store writes', async () => {
    expect(await validateMicroSBOM(await withOverlays(), FLAGGED)).toEqual([])
  })

  it('skips overlays of names the registry lacks', async () => {
    const doc = await withOverlays()
    expect(await validateMicroSBOM(doc, MICRO_SBOM_OVERLAYS)).toEqual([])
  })

  it('reports a scope that is no subject path, or two over one subject, as O1', async () => {
    const doc = await withOverlays()
    const at = doc.findIndex(
      record => record.type === 'overlay' && record.name === 'flag',
    )
    const record = doc[at]
    if (record?.type !== 'overlay' || !('scope' in record)) {
      throw new Error('A flag overlay')
    }
    const strayed: unknown[] = withRecord(doc, at, { ...record, scope: [0] })
    expect(
      (await validateMicroSBOM(strayed, FLAGGED)).map(({ rule }) => rule),
    ).toEqual(['O1'])
    const over: unknown[] = [...doc, { ...record, scope: record.scope.slice(0, 2) }]
    expect(
      (await validateMicroSBOM(over, FLAGGED)).map(({ rule }) => rule),
    ).toEqual(['O1'])
  })

  it('reports a subject count other than its scope has as O2', async () => {
    const doc = await withOverlays()
    const at = doc.findIndex(record => record.type === 'overlay')
    const record = doc[at]
    if (record?.type !== 'overlay' || !('scope' in record)) {
      throw new Error('An overlay')
    }
    const miscounted: unknown[] = withRecord(doc, at, {
      ...record,
      subjects: record.subjects + 1,
    })
    expect(
      (await validateMicroSBOM(miscounted, FLAGGED)).map(({ rule }) => rule),
    ).toEqual(['O2'])
  })

  it('reports a value its spec refuses as O3', async () => {
    const doc = await withOverlays()
    const at = doc.findIndex(
      record => record.type === 'overlay' && record.name === 'flag',
    )
    const record = doc[at]
    if (record?.type !== 'overlay' || !('scope' in record)) {
      throw new Error('A flag overlay')
    }
    const { scope, subjects } = record
    const refused: unknown[] = withRecord(doc, at, {
      type: 'overlay',
      name: 'flag',
      scope,
      subjects,
      at: [0],
      entries: ['yes'],
    })
    expect(
      (await validateMicroSBOM(declaredIn(FLAGGED, refused), FLAGGED)).map(
        ({ rule }) => rule,
      ),
    ).toEqual(['O3'])
  })
})

type Advisory = { id: string }

const SHARED: GraphOverlayRegistry<{
  'example.advisory': Advisory
  'example.note': Advisory
  'example.affects': Advisory
}> = {
  'example.advisory': {
    shared: true,
    value: { type: 'json' },
    isValue: (value: unknown): value is Advisory =>
      typeof value === 'object' && value !== null && 'id' in value,
  },
  'example.note': {
    shared: true,
    value: { type: 'json' },
    isValue: (value: unknown): value is Advisory =>
      typeof value === 'object' && value !== null && 'id' in value,
  },
  'example.affects': {
    subject: 'package',
    repeatable: true,
    value: { type: 'shared', name: 'example.advisory', value: { type: 'json' } },
    isValue: (value: unknown): value is Advisory =>
      typeof value === 'object' && value !== null && 'id' in value,
  },
}

async function withShared(ids: readonly string[] = ['EX-1', 'EX-2']): Promise<MicroSBOM> {
  const { store } = reactor(newStore())
  const overlays = new MicroSBOMOverlays(store, SHARED)
  const numbering = await store.numbering()
  const [first = -1, ...rest] = numbering.table('package')
  for (const pkg of rest) {
    overlays.set('example.affects', [pkg], { id: 'EX-1' })
  }
  for (const id of ids) {
    overlays.set('example.affects', [first], { id })
  }
  return overlays.document()
}

async function sharedRules(doc: readonly unknown[]): Promise<MicroSBOMRule[]> {
  return (await validateMicroSBOM(declaredIn(SHARED, doc), SHARED)).map(
    ({ rule }) => rule,
  )
}

function named(doc: readonly unknown[], name: string): number {
  const at = doc.findIndex(
    record =>
      isObject(record) && record['type'] === 'overlay' && record['name'] === name,
  )
  if (at < 0) {
    throw new Error(`No record named ${name}`)
  }
  return at
}

function recordAt(doc: readonly unknown[], at: number): Record<string, unknown> {
  const record = doc[at]
  if (!isObject(record)) {
    throw new Error(`No record at ${at}`)
  }
  return record
}

describe('validateMicroSBOM on shared types', () => {
  it("accepts the item spaces a store writes, and items of a shared type no value holds", async () => {
    const doc = await withShared()
    expect(await sharedRules(doc)).toEqual([])
    const unheld = { type: 'overlay', name: 'example.note', scope: [], subjects: 1, entries: [{ id: 'EX-3' }] }
    expect(await sharedRules([...doc, unheld])).toEqual([])
  })

  it('reports an item number past its space, or an item its spec refuses, as O3', async () => {
    const doc = await withShared()
    const affects = named(doc, 'example.affects')
    const record = recordAt(doc, affects)
    const entries = Array.isArray(record['entries']) ? record['entries'] : []
    expect(await sharedRules(withRecord(doc, affects, { ...record, entries: entries.map(() => [2]) }))).toEqual(['O3'])
    const refused = { type: 'overlay', name: 'example.note', scope: [], subjects: 1, entries: ['EX-3'] }
    expect(await sharedRules([...doc, refused])).toEqual(['O3'])
  })

  it('reports two equal chunks as W8, and a chunk after a scoped overlay as W11', async () => {
    const doc = await withShared(Array.from({ length: 12 }, (_, at) => `EX-${at}`.padEnd(200, '.')))
    const chunk = doc.findIndex((record: unknown) => isObject(record) && String(record['name']).endsWith('/chunk'))
    expect(chunk).toBeGreaterThan(0)
    expect(await sharedRules([...doc.slice(0, chunk), doc[chunk], ...doc.slice(chunk)])).toEqual(['W8'])
    const late = { type: 'overlay', name: 'example.affects/entries/chunk', value: [[0]] }
    expect(await sharedRules([...doc, late])).toEqual(['W11'])
  })

  it('reports a space record with a scope, a second one, or one of no spot, as O1', async () => {
    const doc = await withShared()
    const space = named(doc, 'example.advisory')
    const record = recordAt(doc, space)
    expect(await sharedRules(withRecord(doc, space, { ...record, scope: [0] }))).toEqual(['O1'])
    expect(await sharedRules([...doc, record])).toEqual(['O1'])
    expect(await sharedRules([...doc, { ...record, name: 'example.advisory/id' }])).toEqual(['O1'])
  })

  it('reports an unscoped record that is no chunk as O1, and one with no JSON value as O3, but skips one of no declared overlay', async () => {
    const doc = await withShared()
    const scoped = doc.findIndex(record => isObject(record) && 'scope' in record)
    const insert = (record: unknown) => [...doc.slice(0, scoped), record, ...doc.slice(scoped)]
    expect(await sharedRules(insert({ type: 'overlay', name: 'example.note', value: { id: 'EX-3' } }))).toEqual(['O1'])
    for (const chunk of [
      { type: 'overlay', name: 'example.affects/entries/chunk' },
      { type: 'overlay', name: 'example.affects/entries/chunk', value: Number.NaN },
    ]) {
      expect(await sharedRules(insert(chunk))).toEqual(['O3'])
    }
    const undeclared = { type: 'overlay', name: 'example.unknown/entries/chunk', value: [undefined] }
    expect(await sharedRules(insert(undeclared))).toEqual([])
  })

  it('reports a space record, or a scoped record, without a subject count as O2', async () => {
    const doc = await withShared()
    for (const name of ['example.advisory', 'example.affects']) {
      const at = named(doc, name)
      const { subjects: _, ...uncounted } = recordAt(doc, at)
      expect(await sharedRules(withRecord(doc, at, uncounted))).toEqual(['O2'])
    }
  })
})