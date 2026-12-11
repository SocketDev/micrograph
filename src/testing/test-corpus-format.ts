import { readFileSync } from 'node:fs'

import { MICRO_SBOM_HEADER, isObject } from '../format/document.js'
import { validateMicroSBOM } from '../format/validate.js'
import { graphScopedSpec, graphSubjectValueType } from '../overlay/overlay-registry.js'
import { canonicalJson, compareCodeUnits } from '../util/canonical-json.js'
import { GRAPH_MAX_DEPTH } from '../util/i-json.js'
import { compactDocument, documentLines, field } from './test-corpus.js'
import { below, random } from './test-scenarios.js'
import { example, exampleDoc } from './test-domain.js'
import { exportedText, withValues } from './test-generated-values.js'
import { lockfileDocument } from './test-corpus-documents.js'
import { fieldsAt } from './test-walk-reference.js'
import { ReferenceWriter, referenceOverlayRecord } from './test-chunks-reference.js'
import { CORPUS_REGISTRIES } from './test-corpus.js'
import { referenceDeclarations } from './test-declarations-reference.js'

import type { CorpusFrom, CorpusRegistryName } from './test-corpus.js'
import type { ReferenceRecord } from './test-chunks-reference.js'

export type Generated = { readonly path: string; readonly text: string }

function matched(pattern: RegExp, text: string): string {
  const [, found] = pattern.exec(text) ?? []
  if (found === undefined) {
    throw new Error(`The docs have no ${pattern}`)
  }
  return found
}

type BuilderNode = Readonly<Record<string, unknown>>

type BuilderValue = { readonly overlay: string; readonly subject: readonly number[]; readonly value: unknown }

type WriteCase = {
  readonly name: string
  readonly from: CorpusFrom
  readonly registry: CorpusRegistryName
  readonly nodes: readonly BuilderNode[]
  readonly values: readonly BuilderValue[]
  readonly expected: string
}

function writeLine({ name, from, registry, nodes, values, expected }: WriteCase): string {
  return JSON.stringify({ name, from, registry, input: { nodes, values }, expected })
}

// One producer, workspace, member and group, the group reading `count` packages directly: canonical
// by inspection, since nothing below a dependency differs.
function flatCore(count: number): { nodes: BuilderNode[]; records: unknown[]; subjects: Record<string, number[]> } {
  const ids = Array.from({ length: count }, (_, at) => `p${String(at).padStart(4, '0')}@1`)
  const nodes: BuilderNode[] = [
    ...ids.map(id => ({ type: 'package', id })),
    ...ids.map((_, at) => ({ type: 'dependency', package: at })),
  ]
  const group = nodes.push({ type: 'dependencyGroup', name: 'main', direct: ids.map((_, at) => count + at) }) - 1
  const member = nodes.push({ type: 'member', key: 'm', dependencyGroups: [group] }) - 1
  const workspace = nodes.push({ type: 'workspace', root: member, members: [member] }) - 1
  const producer = nodes.push({ type: 'producer', tool: 't', workspaces: [workspace] }) - 1
  const position = (index: number) => index + 1
  const records = [
    MICRO_SBOM_HEADER,
    ...ids.map(id => ({ id, type: 'package' })),
    ...ids.map((_, at) => ({ package: position(at), type: 'dependency' })),
    { direct: ids.map((_, at) => position(count + at)), name: 'main', type: 'dependencyGroup' },
    { dependencyGroups: [position(group)], key: 'm', type: 'member' },
    { members: [position(member)], root: position(member), type: 'workspace' },
    { tool: 't', type: 'producer', workspaces: [position(workspace)] },
  ]
  return {
    nodes,
    records,
    subjects: {
      group: [producer, workspace, member, group],
      producer: [producer],
      packages: ids.map((_, at) => at),
      dependencies: ids.map((_, at) => count + at),
    },
  }
}

// A document's text in RS W11's block order, scoped records by declaration, then name (RS §8's writing).
function laidOut(graph: readonly unknown[], unscoped: readonly string[], scoped: readonly string[]): string {
  const named = scoped
    .map(text => {
      const record = JSON.parse(text)
      const declaration = field(record, 'declaration')
      return { text, name: String(field(record, 'name')), declaration: typeof declaration === 'number' ? declaration : -1 }
    })
    .sort((a, b) => a.declaration - b.declaration || compareCodeUnits(a.name, b.name))
  return `[${[...graph.map(canonicalJson), ...unscoped, ...named.map(({ text }) => text)].join(',')}]`
}

function writtenDocument(
  registry: CorpusRegistryName,
  graph: readonly unknown[],
  records: readonly (ReferenceRecord | undefined)[],
  others: readonly unknown[] = [],
): string {
  const writer = new ReferenceWriter()
  const names: string[] = []
  for (const record of records) {
    if (record) {
      writer.scoped(record, graphSubjectValueType(graphScopedSpec(CORPUS_REGISTRIES[registry], record.name)))
      names.push(record.name)
    }
  }
  const declarations = referenceDeclarations(CORPUS_REGISTRIES[registry], names, graph.length)
  const { unscoped, scoped } = writer.records(graph.length + declarations.lines.length, declarations.declarationOf)
  return laidOut(graph, [...declarations.lines, ...unscoped], [...others.map(canonicalJson), ...scoped])
}

function exampleParts(): { graph: unknown[]; scoped: unknown[] } {
  const doc = exampleDoc()
  const at = doc.findIndex(record => field(record, 'type') === 'overlay')
  return { graph: doc.slice(0, at), scoped: doc.slice(at) }
}

type Core = ReturnType<typeof flatCore>

function producerPackageValues(core: Core, overlay: string, perSubject: readonly unknown[]): BuilderValue[] {
  return perSubject.flatMap((value, at): BuilderValue[] =>
    value === undefined
      ? []
      : [{ overlay, subject: [...(core.subjects['producer'] ?? []), core.subjects['packages']?.[at] ?? -1], value }],
  )
}

function useValues(core: Core, overlay: string, perSubject: readonly unknown[]): BuilderValue[] {
  return perSubject.flatMap((value, at): BuilderValue[] =>
    Array.isArray(value)
      ? value.map(each => ({
          overlay,
          subject: [...(core.subjects['group'] ?? []), core.subjects['dependencies']?.[at] ?? -1],
          value: each,
        }))
      : [],
  )
}

function formCases(): WriteCase[] {
  const count = 40
  const patterns: readonly (readonly [string, (at: number) => unknown])[] = [
    ['runs', at => ({ v: Math.floor(at / 10) })],
    ['alternating', at => ({ v: at % 2 })],
    ['sparse-shared', at => (at % 5 === 2 ? { v: 'shared' } : undefined)],
    ['sparse-runs', at => (at < 30 ? undefined : { v: at < 35 ? 1 : 2 })],
    ['distinct', at => (at % 3 ? { v: at } : undefined)],
    ['every-distinct', at => ({ v: at })],
    ['one', at => (at === 17 ? { v: 'only' } : undefined)],
    ['none', () => undefined],
    ['all-equal', () => ({ v: 0 })],
    ['many-runs', at => ({ v: Math.floor(at / 4) % 3 })],
    ['repeatable', at => (at % 4 ? [{ v: at % 2 }, { v: 'x' }] : undefined)],
  ]
  const cases: WriteCase[] = []
  for (const [label, valueAt] of patterns) {
    const core = flatCore(count)
    const repeatable = label === 'repeatable'
    const overlay = repeatable ? 'test.use' : 'test.producerPackage'
    const perSubject = Array.from({ length: count }, (_, at) => valueAt(at))
    const scope = repeatable ? [2 * count + 4, 2 * count + 3, 2 * count + 2, 2 * count + 1] : [2 * count + 4]
    cases.push({
      name: `forms/${label}`,
      from: 'reference',
      registry: 'test',
      nodes: core.nodes,
      values: repeatable ? useValues(core, overlay, perSubject) : producerPackageValues(core, overlay, perSubject),
      expected: writtenDocument('test', core.records, [referenceOverlayRecord(overlay, scope, perSubject, repeatable)]),
    })
  }
  const wide = flatCore(200)
  const values = Array.from({ length: 200 }, (_, at) => ({ v: at % 62 }))
  cases.push({
    name: 'forms/wide-symbols',
    from: 'reference',
    registry: 'test',
    nodes: wide.nodes,
    values: producerPackageValues(wide, 'test.producerPackage', values),
    expected: writtenDocument('test', wide.records, [referenceOverlayRecord('test.producerPackage', [2 * 200 + 4], values, false)]),
  })
  return cases
}

function randomNaturals(seed: number, length: number, bound: number): number[] {
  const next = random(seed)
  return Array.from({ length }, () => below(next, bound))
}

function words(prefix: string, length: number): string[] {
  return Array.from({ length }, (_, at) => `${prefix}${at}`)
}

// Lists inline, chunked once, and chunked over several levels, holding shared values and nested lists.
function chunkCases(): WriteCase[] {
  const count = 12
  const core = flatCore(count)
  const producer = [2 * count + 4]
  const group = [2 * count + 4, 2 * count + 3, 2 * count + 2, 2 * count + 1]
  const note = (at: number) => (at % 3 ? { id: `n${at % 4}` } : { text: 'x'.repeat(at), '10': at, '9': [{ b: 1, a: [] }] })
  const lists = Array.from({ length: count }, (_, at) =>
    at % 4 === 3
      ? undefined
      : {
          lines: randomNaturals(at + 1, [2, 9, 1500, 40][at % 4] ?? 0, at % 4 === 2 ? 1e9 : 50),
          notes: Array.from({ length: [0, 12, 3, 80][at % 4] ?? 0 }, (_, each) => note(each + at)),
        },
  )
  const tags = Array.from({ length: count }, (_, at) =>
    at % 2 ? undefined : { 'a/b~c': randomNaturals(at + 7, 4 + 30 * at, 1e9), byName: { x: words('x'.repeat(100), at), y: ['y'] } },
  )
  const items = Array.from({ length: count }, (_, at) =>
    at % 5 ? undefined : Array.from({ length: 6 + 2 * at }, (_, each) => ({ tags: words(`t${each}-`.padEnd(50, '-'), each) })),
  )
  return [
    {
      name: 'chunks/lists',
      from: 'reference',
      registry: 'test',
      nodes: core.nodes,
      values: producerPackageValues(core, 'test.lists', lists),
      expected: writtenDocument('test', core.records, [referenceOverlayRecord('test.lists', producer, lists, false)]),
    },
    {
      name: 'chunks/spots',
      from: 'reference',
      registry: 'chunks',
      nodes: core.nodes,
      values: [...useValues(core, 'chunks.items', items), ...producerPackageValues(core, 'chunks.tags', tags)],
      expected: writtenDocument('chunks', core.records, [
        referenceOverlayRecord('chunks.items', group, items, true),
        referenceOverlayRecord('chunks.tags', producer, tags, false),
      ]),
    },
  ]
}

// RS §10's graph as a builder records it, children before parents; references are input indices.
function exampleInput(): { nodes: BuilderNode[]; values: BuilderValue[] } {
  const nodes: BuilderNode[] = []
  const add = (node: BuilderNode) => nodes.push(node) - 1
  const [older, newer, guava, jimfs, a] = [
    'pkg:maven/com.google.guava/failureaccess@1.0.1?type=jar',
    'pkg:maven/com.google.guava/failureaccess@1.0.2?type=jar',
    'pkg:maven/com.google.guava/guava@33.0.0-jre?type=jar',
    'pkg:maven/com.google.jimfs/jimfs@1.3.0?type=jar',
    'pkg:maven/org.example/a@1.0',
  ].map(id => add({ type: 'package', id }))
  const usesNewer = add({ type: 'dependency', package: newer })
  const usesGuava = add({ type: 'dependency', package: guava, dependsOn: [usesNewer] })
  const main = add({ type: 'dependencyGroup', name: 'main', direct: [usesGuava] })
  const test = add({ type: 'dependencyGroup', name: 'test', direct: [usesGuava] })
  const memberA = add({ type: 'member', key: 'org.example:a', package: a, dependencyGroups: [main, test] })
  const usesJimfs = add({ type: 'dependency', package: jimfs, dependsOn: [usesGuava] })
  const usesA = add({ type: 'dependency', member: memberA })
  const usesOlder = add({ type: 'dependency', package: older })
  const usesGuavaOlder = add({ type: 'dependency', package: guava, dependsOn: [usesOlder] })
  const replaced = add({ type: 'replacement', from: usesGuava, to: usesGuavaOlder })
  const mainB = add({ type: 'dependencyGroup', name: 'main', direct: [usesJimfs, usesA], replacements: [replaced] })
  const memberB = add({ type: 'member', key: 'org.example:b', dependencyGroups: [mainB] })
  const parent = add({ type: 'member', key: 'org.example:parent' })
  const workspace = add({ type: 'workspace', root: parent, members: [parent, memberA, memberB] })
  const producer = add({ type: 'producer', tool: 'maven', source: 'pom.xml', workspaces: [workspace] })
  const values: BuilderValue[] = [
    { overlay: 'declarations', subject: [producer, workspace, memberA, usesGuava], value: { end: 961, file: 'a/pom.xml', start: 812 } },
    { overlay: 'definedAt', subject: [producer, workspace, parent], value: { file: 'pom.xml' } },
    { overlay: 'definedAt', subject: [producer, workspace, memberA], value: { file: 'a/pom.xml' } },
    { overlay: 'definedAt', subject: [producer, workspace, memberB], value: { file: 'b/pom.xml' } },
    { overlay: 'environment', subject: [producer, workspace], value: { java: '21.0.3', maven: '3.9.9' } },
    { overlay: 'producer', subject: [producer], value: { name: 'example-tool', version: '1.0.0' } },
  ]
  return { nodes, values }
}

function readmeCase(): WriteCase {
  const readme = readFileSync(new URL('../../README.md', import.meta.url), 'utf8')
  const shown = matched(/writes:\n\n```json\n(.*?)\n```/s, readme)
  const value: unknown = JSON.parse(shown)
  if (JSON.stringify(value, null, 2) !== shown) {
    throw new Error("The README's example is not laid out with two-space indents")
  }
  const expected = JSON.stringify(value)
  const nodes: BuilderNode[] = [
    { type: 'package', id: 'lodash@4.17.21' },
    { type: 'dependency', package: 0 },
    { type: 'dependencyGroup', name: 'main', direct: [1] },
    { type: 'member', key: '.', dependencyGroups: [2] },
    { type: 'workspace', root: 3, members: [3] },
    { type: 'producer', tool: 'example', workspaces: [4] },
  ]
  return {
    name: 'readme',
    from: 'docs',
    registry: 'micro-sbom',
    nodes,
    values: [{ overlay: 'definedAt', subject: [5, 4, 3], value: { file: 'package.json' } }],
    expected,
  }
}

// RS §8's example: §10 with two advisories of a shared type, failureaccess 1.0.1 and 1.0.2 sharing the first.
function sharedTypeCase(): WriteCase {
  const { nodes, values } = exampleInput()
  const section = readFileSync(new URL('../../docs/micro-sbom.md', import.meta.url), 'utf8')
  const block = matched(/adds two declarations.*?```json\n(.*?)```/s, section)
  const lines = block
    .trim()
    .split('\n')
    .map(line => canonicalJson(JSON.parse(line.trim().replace(/,$/, ''))))
  const [advisoryType, affectsType, ids, summaries, affects] = lines
  if (
    lines.length !== 5 ||
    advisoryType === undefined ||
    affectsType === undefined ||
    ids === undefined ||
    summaries === undefined ||
    affects === undefined
  ) {
    throw new Error("RS §8 no longer shows two declarations, a shared type's two member records and a scoped record")
  }
  const { graph, scoped } = exampleParts()
  const expected = laidOut(graph, [advisoryType, affectsType], [...scoped.map(canonicalJson), ids, summaries, affects])
  const member = (line: string, at: number): unknown => {
    const entries = field(JSON.parse(line), 'entries')
    return Array.isArray(entries) ? entries[at] : undefined
  }
  const advisory = (at: number) => ({ id: member(ids, at), summary: member(summaries, at) })
  return {
    name: 'shared-type',
    from: 'docs',
    registry: 'example',
    nodes,
    values: [
      ...values,
      { overlay: 'example.affects', subject: [0], value: advisory(0) },
      { overlay: 'example.affects', subject: [1], value: advisory(0) },
      { overlay: 'example.affects', subject: [2], value: advisory(1) },
    ],
    expected,
  }
}

// RS §8's chunk examples on §10: guava's long list of advisories, and an advisory's long aliases.
function advisoriesCase(): WriteCase {
  const { nodes, values } = exampleInput()
  const { graph, scoped } = exampleParts()
  const advisory = (at: number) => ({
    id: `EX-2026-${at}`,
    summary: `A flaw ${at}`.padEnd(100, '.'),
    ...(at % 3 ? {} : { aliases: words(`ALIAS-${at}-`.padEnd(100, '-'), at + 3) }),
  })
  const perPackage = [[advisory(1)], undefined, Array.from({ length: 20 }, (_, at) => advisory(at + 3)), undefined, undefined]
  return {
    name: 'chunks/advisories',
    from: 'reference',
    registry: 'example',
    nodes,
    values: [
      ...values,
      ...perPackage.flatMap((list, at) => (list ?? []).map(value => ({ overlay: 'example.affects', subject: [at], value }))),
    ],
    expected: writtenDocument('example', graph, [referenceOverlayRecord('example.affects', [], perPackage, true)], scoped),
  }
}

function writeCases(): WriteCase[] {
  const { nodes, values } = exampleInput()
  return [
    readmeCase(),
    { name: 'spec-example', from: 'docs', registry: 'micro-sbom', nodes, values, expected: compactDocument(example('micro-sbom.md')) },
    sharedTypeCase(),
    ...formCases(),
    advisoriesCase(),
    ...chunkCases(),
  ]
}

type ValidateCase = {
  readonly name: string
  readonly document: readonly unknown[]
  readonly expected: readonly string[]
  readonly lockfileForm?: false
  readonly registry?: CorpusRegistryName
}

// RS §10's document with each record `edit` names changed, or dropped where it gives undefined.
function edited(edit: Readonly<Record<number, (record: Record<string, unknown>) => unknown>>): unknown[] {
  const doc = exampleDoc()
  return doc.flatMap((record, at) => {
    const change = edit[at]
    if (!change) {
      return [record]
    }
    const changed = change({ ...fieldsAt(doc, at) })
    return changed === undefined ? [] : [changed]
  })
}

function validateCases(): ValidateCase[] {
  const set = (fields: Record<string, unknown>) => (record: Record<string, unknown>) => ({ ...record, ...fields })
  const without = (name: string) => (record: Record<string, unknown>) => {
    const { [name]: _, ...rest } = record
    return rest
  }
  return [
    { name: 'valid', document: exampleDoc(), expected: [] },
    { name: 'valid-without-lockfile-form', document: exampleDoc(), expected: [], lockfileForm: false },
    { name: 'W0/spec', document: edited({ 0: set({ spec: 'other' }) }), expected: ['W0'] },
    { name: 'W0/second-header', document: [...exampleDoc(), MICRO_SBOM_HEADER], expected: ['W0'] },
    { name: 'E5/version', document: edited({ 0: set({ version: 2 }) }), expected: ['E5'] },
    { name: 'E3/not-an-object', document: [...exampleDoc(), 'text'], expected: ['E3'] },
    { name: 'W1/target', document: edited({ 6: set({ package: 7 }) }), expected: ['W1'] },
    { name: 'W2/both-forms', document: edited({ 6: set({ member: 16 }) }), expected: ['W2'] },
    { name: 'W2/incomplete-alone', document: edited({ 6: set({ incomplete: true }) }), expected: ['W2'] },
    { name: 'W2/module-unresolved', document: edited({ 9: set({ unresolved: true }) }), expected: ['W2'] },
    { name: 'W3/root', document: edited({ 19: set({ root: 16, members: [18, 17] }) }), expected: ['W3', 'W3b'] },
    { name: 'W3c/keys', document: edited({ 17: set({ key: 'org.example:a' }) }), expected: ['W3c'] },
    { name: 'W3d/group-names', document: edited({ 15: set({ name: 'main', unresolved: true }) }), expected: ['W3d'] },
    { name: 'W4/ordered-repeat', document: edited({ 15: set({ direct: [7, 7] }) }), expected: ['W4'] },
    {
      name: 'W4/set-order',
      document: edited({ 19: set({ unreached: [10, 6] }) }),
      expected: ['W4'],
      lockfileForm: false,
    },
    { name: 'W5/empty-list', document: edited({ 13: set({ direct: [7], replacements: [] }) }), expected: ['W5'] },
    { name: 'W7/unreachable', document: edited({ 16: without('package') }), expected: ['W7'] },
    { name: 'W8/alike-groups', document: edited({ 15: set({ name: 'main' }) }), expected: ['W3d', 'W8'] },
    { name: 'W8/equal-packages', document: edited({ 1: set({ id: 'pkg:maven/com.google.guava/failureaccess@1.0.2?type=jar' }) }), expected: ['W8'] },
    { name: 'W12/same-ends', document: edited({ 12: set({ to: 7 }) }), expected: ['W12', 'W7'] },
    { name: 'W12/other-package', document: edited({ 12: set({ to: 10 }) }), expected: ['W12', 'W7'] },
    { name: 'W14/no-workspace', document: edited({ 20: without('workspaces') }), expected: ['W14', 'W7'] },
  ]
}

// RS §10 with `example.affects` and `example.hash` on its packages, as the reference writes them.
function exampleWith(affects: readonly unknown[], hashes: readonly unknown[] = []): unknown[] {
  const { graph, scoped } = exampleParts()
  return JSON.parse(
    writtenDocument(
      'example',
      graph,
      [referenceOverlayRecord('example.affects', [], affects, true), referenceOverlayRecord('example.hash', [], hashes, false)],
      scoped,
    ),
  )
}

type Edit = (record: Record<string, unknown>) => unknown

// `doc` with each overlay record `edits` names changed, or dropped where its edit gives undefined;
// `chunks` before its scoped records and `scoped` after them, each naming its overlay's declaration.
function editedOverlays(
  doc: readonly unknown[],
  edits: Readonly<Record<string, Edit>>,
  { chunks = [], scoped = [] }: { chunks?: readonly unknown[]; scoped?: readonly unknown[] } = {},
): unknown[] {
  const first = doc.findIndex(record => field(record, 'scope') !== undefined)
  const ownerOf = (record: unknown) => String(field(record, 'name')).split('/')[0]
  const declarations = new Map(
    doc.flatMap(record => {
      const declaration = field(record, 'declaration')
      return declaration === undefined ? [] : [[ownerOf(record), declaration]]
    }),
  )
  const declared = (record: unknown) => {
    const declaration = declarations.get(ownerOf(record))
    return declaration === undefined || !isObject(record) ? record : { ...record, declaration }
  }
  const edited = doc.flatMap(record => {
    const edit = edits[String(field(record, 'name'))]
    if (!edit || field(record, 'scope') === undefined) {
      return [record]
    }
    const changed = edit({ ...fieldsAt(doc, doc.indexOf(record)) })
    return changed === undefined ? [] : [changed]
  })
  return [...edited.slice(0, first), ...chunks.map(declared), ...edited.slice(first), ...scoped.map(declared)]
}

// Where `doc`'s scoped records start: the position the first of `chunks` added before them takes.
function scopedStart(doc: readonly unknown[]): number {
  return doc.findIndex(record => field(record, 'scope') !== undefined)
}

function overlayCases(): ValidateCase[] {
  const set = (fields: Record<string, unknown>) => (record: Record<string, unknown>) => ({ ...record, ...fields })
  const at = (position: number, value: unknown) => [undefined, undefined, undefined, undefined, undefined].map((none, each) => (each === position ? value : none))
  const flaw = (fields: Record<string, unknown> = {}) => ({ id: 'EX-1', summary: 'A flaw', ...fields })
  const valid = exampleWith(at(2, [flaw({ aliases: ['a', 'b'] })]))
  const two = exampleWith([[flaw()], undefined, [flaw({ id: 'EX-2' })], undefined, undefined])
  const many = words('alias-', 400)
  const chunked = exampleWith(at(2, [flaw({ aliases: many })]))
  const leaves = chunked.filter(record => String(field(record, 'name')).endsWith('/chunk'))
  if (!leaves.some(record => field(record, 'name') === 'example.advisory/aliases/value/chunk')) {
    throw new Error('The chunk cases need aliases the reference writes in chunks')
  }
  const aliasesChunk = (value: unknown) => ({ name: 'example.advisory/aliases/value/chunk', type: 'overlay', value })
  const numbers = (count: number) => Array.from({ length: count }, (_, each) => each)
  const nine = exampleWith(at(2, [flaw({ aliases: words('a', 9) })]))
  const ninePlaced = (value: unknown) => set({ entries: [value] })
  const hashes = exampleWith([], at(1, { alg: 'SHA-1', content: 'ab01' }).map((value, each) => (each === 2 ? { alg: 'X', content: 'Not hex' } : value)))
  const cases: ValidateCase[] = [
    { name: 'O/valid', document: valid, expected: [] },
    { name: 'O/valid-chunked', document: chunked, expected: [] },
    { name: 'O/valid-hashes', document: hashes, expected: [] },
    {
      name: 'O/shared-unheld',
      document: editedOverlays(valid, {
        'example.advisory/aliases': set({ at: [0], subjects: 2 }),
        'example.advisory/id': set({ entries: ['EX-1', 'EX-2'], subjects: 2 }),
        'example.advisory/summary': set({ entries: ['A flaw', 'A flaw'], subjects: 2 }),
      }),
      expected: [],
    },
    { name: 'O/small-in-place', document: nine, expected: [] },
    { name: 'O1/space-scope', document: editedOverlays(valid, { 'example.advisory/id': set({ scope: [20] }) }), expected: ['O1'] },
    {
      name: 'O1/space-twice',
      document: editedOverlays(valid, {}, { scoped: [{ entries: ['EX-1'], name: 'example.advisory/id', scope: [], subjects: 1, type: 'overlay' }] }),
      expected: ['O1'],
    },
    {
      name: 'O1/unknown-spot',
      document: editedOverlays(valid, {}, { scoped: [{ entries: ['x'], name: 'example.advisory/nope', scope: [], subjects: 1, type: 'overlay' }] }),
      expected: ['O1'],
    },
    { name: 'O2/space-count', document: editedOverlays(valid, { 'example.advisory/summary': set({ entries: ['A flaw', 'B'], subjects: 2 }) }), expected: ['O2'] },
    { name: 'O2/entries-short', document: editedOverlays(valid, { 'example.affects': set({ at: undefined, entries: [[0], [0], [0], [0]] }) }), expected: ['O2'] },
    {
      name: 'O2/entries-with-column',
      document: editedOverlays(valid, { 'example.affects': set({ at: undefined, entries: [[0], [0], [0], [0], [0]], column: '00000' }) }),
      expected: ['O2'],
    },
    { name: 'O/valid-every-subject', document: editedOverlays(valid, { 'example.affects': set({ at: undefined, entries: [[0], [0], [0], [0], [0]] }) }), expected: [] },
    { name: 'O3/shared-member-type', document: editedOverlays(valid, { 'example.advisory/id': set({ entries: [7] }) }), expected: ['O3'] },
    { name: 'O3/item-order', document: editedOverlays(two, { 'example.advisory/id': set({ entries: ['EX-2', 'EX-1'] }) }), expected: ['O3'] },
    { name: 'O3/item-range', document: editedOverlays(valid, { 'example.affects': set({ entries: [[3]] }) }), expected: ['O3'] },
    { name: 'O3/unheld-item', document: editedOverlays(valid, { 'example.advisory/aliases/': set({ entries: ['a', 'b', 'c'], subjects: 3 }) }), expected: ['O3'] },
    { name: 'O3/union-both', document: editedOverlays(hashes, { 'example.hash/content/text': set({ at: undefined, entries: ['Text', 'Not hex'] }) }), expected: ['O3'] },
    { name: 'O3/union-later', document: editedOverlays(hashes, { 'example.hash/content/text': set({ entries: ['cafe'] }) }), expected: ['O3'] },
    { name: 'O3/hex-spelling', document: editedOverlays(hashes, { 'example.hash/content/hex': set({ entries: ['qwE'] }) }), expected: ['O3'] },
    { name: 'O3/hex-empty', document: editedOverlays(hashes, { 'example.hash/content/hex': set({ entries: [''] }) }), expected: ['O3'] },
    { name: 'O4/inline-long', document: editedOverlays(chunked, { 'example.advisory/aliases': set({ entries: [numbers(400)] }) }), expected: ['O4'] },
    {
      name: 'O4/short-chunk',
      document: editedOverlays(nine, { 'example.advisory/aliases': ninePlaced(scopedStart(nine)) }, { chunks: [aliasesChunk([0, 1])] }),
      expected: ['O4'],
    },
    {
      name: 'O4/small-chunk',
      document: editedOverlays(nine, { 'example.advisory/aliases': ninePlaced(scopedStart(nine)) }, { chunks: [aliasesChunk(numbers(9))] }),
      expected: ['O4'],
    },
    {
      name: 'O4/other-split',
      document: editedOverlays(
        chunked,
        { 'example.advisory/aliases': ninePlaced(scopedStart(chunked) + 2) },
        {
          chunks: [
            aliasesChunk(numbers(200)),
            aliasesChunk(numbers(400).slice(200)),
            { name: 'example.advisory/aliases/value/chunks', type: 'overlay', value: [scopedStart(chunked), scopedStart(chunked) + 1] },
          ],
        },
      ),
      expected: ['O4'],
    },
    { name: 'O4/not-a-chunk', document: editedOverlays(chunked, { 'example.advisory/aliases': ninePlaced(3) }), expected: ['O4'] },
  ]
  return cases.map(each => ({ ...each, registry: 'example' }))
}

function validateLine({ name, document, expected, lockfileForm, registry }: ValidateCase): string {
  return JSON.stringify({
    name,
    from: 'construction',
    registry: registry ?? 'micro-sbom',
    ...(lockfileForm === undefined ? {} : { options: { lockfileForm } }),
    document,
    expected: [...expected].sort(),
  })
}

type TextAnswer = { readonly refused: string } | { readonly rules: readonly string[] }

type TextCase = {
  readonly name: string
  readonly text: string
  readonly expected: TextAnswer
  readonly parsed?: TextAnswer
}

// RS §10's text with the header's members, and the first package's id, as written here.
function textCases(): TextCase[] {
  const doc = JSON.stringify(exampleDoc())
  const header = '"type":"header"'
  const id = '"pkg:maven/com.google.guava/failureaccess@1.0.1?type=jar"'
  if (!doc.includes(header) || !doc.includes(id)) {
    throw new Error('The text cases need RS §10 as written')
  }
  const text = (members: string, value = id) => doc.replace(header, `${header}${members}`).replace(id, value)
  const refused = (problem: string) => ({ refused: `Document text: ${problem}` })
  const accepted = { rules: [] }
  const beyond = "has a number beyond binary64's range"
  // The header object is at depth 2.
  const nested = (depth: number) => `,"n":${'['.repeat(depth - 2)}1${']'.repeat(depth - 2)}`
  const deep = `nests deeper than ${GRAPH_MAX_DEPTH}`
  const records = exampleDoc()
  const overlays = records.findIndex(record => field(record, 'type') === 'overlay')
  const producer = overlays - 1
  const flag = { name: 'example.flag', subject: 'producer', type: 'declaration', value: { type: 'true' } }
  const flagged = (declaration: number) => ({ declaration, entries: [true], name: 'example.flag', scope: [], subjects: 1, type: 'overlay' })
  return [
    {
      name: 'blocks/declaration',
      text: JSON.stringify([...records.slice(0, overlays), flag, ...records.slice(overlays), flagged(overlays)]),
      expected: accepted,
    },
    { name: 'blocks/declaration-after-overlay', text: JSON.stringify([...records, flag]), expected: { rules: ['W11'] } },
    {
      name: 'blocks/producer-after-declaration',
      text: JSON.stringify([...records.slice(0, producer), flag, records[producer], flagged(producer)]),
      expected: { rules: ['W11'] },
    },
    { name: 'valid/escaped-pair', text: text('', '"pkg:generic/a\\ud83d\\ude00@1"'), expected: accepted },
    { name: 'valid/largest-number', text: text(',"n":-1.7976931348623157e308'), expected: accepted },
    { name: 'valid/underflow', text: text(',"n":1e-400'), expected: accepted },
    { name: 'valid/long-number', text: text(`,"n":1${'0'.repeat(308)}`), expected: accepted },
    { name: 'valid/deepest', text: text(nested(GRAPH_MAX_DEPTH)), expected: accepted },
    { name: 'valid/range-edges', text: text('', '"pkg:generic/\\ufdcf\\ufdf0@1"'), expected: accepted },
    { name: 'lone-surrogate', text: text('', '"pkg:generic/\\ud800@1"'), expected: refused('has a lone surrogate') },
    { name: 'lone-surrogate/low', text: text('', '"pkg:generic/\\udc00@1"'), expected: refused('has a lone surrogate') },
    { name: 'lone-surrogate/reversed', text: text('', '"pkg:generic/\\ude00\\ud83d@1"'), expected: refused('has a lone surrogate') },
    { name: 'lone-surrogate/name', text: text(',"\\udfff":1'), expected: refused('has a lone surrogate') },
    { name: 'noncharacter/escaped', text: text('', '"pkg:generic/\\uffff@1"'), expected: refused('has noncharacter U+FFFF') },
    {
      name: 'noncharacter/escaped-pair',
      text: text('', '"pkg:generic/\\udbff\\udfff@1"'),
      expected: refused('has noncharacter U+10FFFF'),
    },
    {
      name: 'noncharacter/after-pair',
      text: text('', '"pkg:generic/\\ud83d\\ude00\\ufdef@1"'),
      expected: refused('has noncharacter U+FDEF'),
    },
    { name: 'noncharacter/raw-name', text: text(',"\u{1fffe}":1'), expected: refused('has noncharacter U+1FFFE') },
    { name: 'number/exponent', text: text(',"n":-1e400'), expected: refused(beyond) },
    { name: 'number/digits', text: text(`,"n":1${'0'.repeat(309)}`), expected: refused(beyond) },
    { name: 'first-in-order', text: text(',"n":1e400', '"\\ud800"'), expected: refused(beyond) },
    { name: 'depth', text: text(nested(GRAPH_MAX_DEPTH + 1)), expected: refused(deep) },
    { name: 'depth/first-in-order', text: text(nested(GRAPH_MAX_DEPTH + 1), '"\\ud800"'), expected: refused(deep) },
    { name: 'text-before-rules', text: text(',"n":1e400', '1'), expected: refused(beyond) },
    {
      name: 'duplicate-name',
      text: text(`,"type":"header"`),
      expected: refused('duplicate member "type"'),
      parsed: accepted,
    },
    {
      name: 'duplicate-name/escaped',
      text: text(`,"\\u0074ype":"header"`),
      expected: refused('duplicate member "type"'),
      parsed: accepted,
    },
  ]
}

type RoundTrip = {
  readonly name: string
  readonly from: CorpusFrom
  readonly micrograph: string
  readonly macrograph: string
  readonly registry: CorpusRegistryName
}

function examplesMacrograph(): string {
  const section = readFileSync(new URL('../../docs/micro-sbom.md', import.meta.url), 'utf8')
  const block = matched(/The same document as a macrograph.*?```json\n(.*?)```/s, section)
  return block
}

const EXAMPLES = ['single-project', 'workspace-modules', 'dependency-groups', 'replacement', 'cycle', 'shared-type', 'composition']

async function roundTrips(): Promise<{ cases: RoundTrip[]; files: Generated[] }> {
  const files: Generated[] = []
  const cases: RoundTrip[] = []
  const add = async (name: string, from: CorpusFrom, registry: CorpusRegistryName, micrograph: string, macrograph: string) => {
    const problems = await validateMicroSBOM(JSON.parse(compactDocument(micrograph)), CORPUS_REGISTRIES[registry])
    if (problems.length) {
      throw new Error(`Round trip ${name} breaks ${problems.map(problem => problem.rule).join(', ')}`)
    }
    files.push({ path: `format/micrographs/${name}.json`, text: micrograph })
    files.push({ path: `format/macrographs/${name}.json`, text: macrograph })
    cases.push({ name, from, registry, micrograph: name, macrograph: name })
  }
  await add('spec-example', 'docs', 'micro-sbom', documentLines(exampleDoc()), examplesMacrograph())
  for (const name of EXAMPLES) {
    const read = (file: string) => readFileSync(new URL(`../../examples/${name}/${file}`, import.meta.url), 'utf8')
    await add(`example-${name}`, 'snapshot', name === 'shared-type' || name === 'dependency-groups' ? 'example' : 'micro-sbom', read('micrograph.json'), read('macrograph.json'))
  }
  for (const seed of [1, 2, 3, 4]) {
    const overlays = await withValues(await lockfileDocument(seed, 1 + (seed % 2), seed % 2 === 0), seed)
    const micrograph = await exportedText(overlays, { encoding: 'micrograph' })
    const macrograph = await exportedText(overlays, { encoding: 'macrograph' })
    await add(`generated-${seed}`, 'snapshot', 'test', documentLines(JSON.parse(micrograph)), macrograph)
  }
  return { cases, files }
}

export async function formatFiles(): Promise<Generated[]> {
  const { cases, files } = await roundTrips()
  return [
    { path: 'format/validate.jsonl', text: `${[...validateCases(), ...overlayCases()].map(validateLine).join('\n')}\n` },
    { path: 'format/text.jsonl', text: `${textCases().map(({ name, ...each }) => JSON.stringify({ name, from: 'construction', registry: 'micro-sbom', ...each })).join('\n')}\n` },
    { path: 'format/write.jsonl', text: `${writeCases().map(writeLine).join('\n')}\n` },
    { path: 'format/roundtrip.jsonl', text: `${cases.map(each => JSON.stringify(each)).join('\n')}\n` },
    ...files,
  ]
}
