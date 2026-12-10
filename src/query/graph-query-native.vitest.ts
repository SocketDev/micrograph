import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

import { describe, expect, it } from 'vitest'

import { RICH_SBOM_SPEC } from '../format/document.js'
import { ATLAS, atlas, atlasOverlaid, atlasRandom, randomAtlas } from '../testing/test-atlas-docs.js'
import { randomModules } from '../testing/test-utils.js'
import { graphQueryRecords } from './graph-query-model.js'
import {
  GRAPH_QUERY_NATIVE_VERSION,
  GraphQueryNativeEngine,
  loadGraphQueryNative,
} from './graph-query-native.js'
import { GraphQueryEngine, Q } from './graph-query.js'

import type { GraphSubjectSet } from './graph-query-subjects.js'
import type { AtlasOverlays } from '../testing/test-atlas-docs.js'
import type {
  GraphQueryParams,
  GraphQueryResult,
  GraphQuerySort,
  GraphQueryValue,
  QueryExpr,
} from './graph-query.js'
import type { NativeQueryResult } from './graph-query-native.js'

const path = process.env['MICROGRAPH_NATIVE']
const native = path ? loadGraphQueryNative(path) : undefined

it('names the version its native build declares', () => {
  const manifest = readFileSync(fileURLToPath(new URL('../../Cargo.toml', import.meta.url)), 'utf8')
  expect(manifest).toContain(`version = "${GRAPH_QUERY_NATIVE_VERSION}"`)
})

it('refuses a module that is not the native build', () => {
  expect(() => loadGraphQueryNative(fileURLToPath(new URL('../../package.json', import.meta.url)))).toThrow(
    'is no rich-sbom native build',
  )
})

function set(value: GraphSubjectSet): unknown {
  return {
    kind: value.kind,
    complemented: value.complemented,
    cells: [...value.cells.values()].map(cell => [cell.a, cell.b, cell.mode, [...cell.list]]),
  }
}

// The TypeScript engine's answer in the shape the native build writes.
function shaped(value: GraphQueryValue): unknown {
  switch (value.sort) {
    case 'nodes': {
      const { universe, ...rest } = value
      return universe ? { ...rest, universe: { key: universe.key, kind: universe.kind } } : rest
    }
    case 'subjects':
      return { sort: 'subjects', set: set(value.set) }
    case 'occurrences': {
      const { occurrences } = value
      return {
        sort: 'occurrences',
        occurrences: { ...occurrences, reached: set(occurrences.reached), crossed: set(occurrences.crossed) },
      }
    }
    case 'subgraphs':
      return {
        sort: 'subgraphs',
        subgraphs: value.subgraphs.map(graph => ({ ...graph, edges: [...graph.edges] })),
      }
    case 'intos':
      return {
        sort: 'intos',
        intos: value.intos.map(answer => ({ ...answer, unresolved: [...answer.unresolved] })),
      }
    default:
      return value
  }
}

function compared(result: GraphQueryResult): unknown {
  return {
    ...(result.ok ? { value: shaped(result.value) } : { error: result.error }),
    problems: result.problems,
    steps: result.stats.steps,
    held: result.stats.held,
  }
}

function comparedNative(result: NativeQueryResult): unknown {
  return {
    ...(result.ok ? { value: result.value } : { error: result.error }),
    problems: result.problems,
    steps: result.stats.steps,
    held: result.stats.held,
  }
}

const uses = Q.subjects('group').under('use')
const tests = Q.subjects('group', 'name', 'test').under('use')
const ends = uses.except(tests).ends()
const packages = (subjects: typeof uses) => subjects.ends().follow('subject', 'package')
const dependencies = Q.nodes('dependency')
const graphs = Q.subgraph('group', Q.subjects('group'), dependencies)

const queries: QueryExpr<GraphQuerySort>[] = [
  ends,
  ends.follow('subject', 'package'),
  packages(tests).except(packages(uses.except(tests))),
  Q.subjects('memberDependency').ends(),
  Q.subjects('producerPackage').ends(),
  Q.subjects('use').up('group'),
  Q.subjects('memberDependency').up('member'),
  Q.subjects('member').under('memberDependency'),
  Q.subjects('workspace').except(Q.subjects('workspace')).under('use'),
  Q.subjects('use').ends().listers('dependsOn', 'dependency'),
  Q.occurrences('use', dependencies),
  Q.occurrences('use', dependencies).direct(),
  Q.occurrences('use', dependencies).reaching(),
  Q.steps('group', dependencies, 2),
  Q.reverseSteps('group', dependencies),
  Q.rewrites('group', dependencies),
  graphs,
  graphs.shortest(),
  graphs.count(),
  graphs.paths(5),
  graphs.allPaths(),
  Q.into('group', dependencies),
  Q.into('group', dependencies, 'matching'),
  Q.chains('group', Q.nodes('package'), 3),
  Q.chains('group', Q.nodes('package'), 2, { total: true }),
  Q.chains('group', Q.nodes('package'), 4, { together: true, entry: 'matching' }),
  Q.let('all', Q.subjects('use'), all => all.except(all.except(tests)).ends()),
]

describe.skipIf(!native)('the native engine against the TypeScript one', () => {
  it.each(Array.from({ length: 40 }, (_, seed) => seed + 1))('answers alike in the same steps, seed %i', async seed => {
    if (!native) {
      return
    }
    const doc = randomModules(seed, seed % 4 === 0 ? 6 : 1)
    const text = new TextEncoder().encode(JSON.stringify(doc))
    const expected = new GraphQueryEngine(RICH_SBOM_SPEC, graphQueryRecords(RICH_SBOM_SPEC, doc))
    const found = new GraphQueryNativeEngine(native, RICH_SBOM_SPEC, text)
    for (const query of queries) {
      const reference = await expected.run(expected.compile(query))
      const answer = await found.run(found.compile(query))
      expect(comparedNative(answer), JSON.stringify(query.node)).toEqual(compared(reference))
    }
  })

  it.each([3, 8, 12])('stops alike at each limit, seed %i', async seed => {
    if (!native) {
      return
    }
    const doc = randomModules(seed, 3)
    const text = new TextEncoder().encode(JSON.stringify(doc))
    for (const query of queries) {
      const fresh = new GraphQueryEngine(RICH_SBOM_SPEC, graphQueryRecords(RICH_SBOM_SPEC, doc))
      const { stats } = await fresh.run(fresh.compile(query))
      for (const limits of [
        { budget: stats.steps - 1 },
        { memoryLimit: stats.held - 1 },
        { budget: Infinity },
        { timeLimitMs: 0 },
      ]) {
        const expected = new GraphQueryEngine(RICH_SBOM_SPEC, graphQueryRecords(RICH_SBOM_SPEC, doc))
        const found = new GraphQueryNativeEngine(native, RICH_SBOM_SPEC, text)
        const reference = await expected.run(expected.compile(query), limits)
        const answer = await found.run(found.compile(query), limits)
        expect(comparedNative(answer), JSON.stringify(query.node)).toEqual(compared(reference))
      }
    }
  })
})

const scenic = Q.overlay('atlas.scenic').exists()
const toll = Q.overlay('atlas.toll')
const open = Q.overlay('atlas.open')
const atP0 = Q.nodes('place', 'code', 'p0').listers('at', 'stop')
const atD = Q.nodes('place', 'code', 'D').listers('at', 'stop')

const atlasQueries: { query: QueryExpr<GraphQuerySort>; params: GraphQueryParams }[] = [
  { query: Q.subjects('route').where(scenic), params: {} },
  { query: Q.subjects('leg').where(scenic.on('route')), params: {} },
  { query: Q.subjects('leg').where(scenic.on('route').not()), params: {} },
  { query: Q.subjects('leg').where(toll.eq(2)), params: {} },
  { query: Q.subjects('leg').where(toll.exists().not()).ends().follow('at', 'place'), params: {} },
  { query: Q.subjects('region').where(open.eq('summer')).under('leg'), params: {} },
  { query: Q.subjects('leg').where(open.eq('winter').on('region')), params: {} },
  { query: Q.nodes('place').except(Q.subjects('leg').where(scenic.on('route')).ends().follow('at', 'place')), params: {} },
  { query: Q.nodes('place', 'code', '*1'), params: {} },
  { query: Q.nodes('place', 'code', '?'), params: {} },
  { query: Q.nodes('place', 'code', Q.param('code')), params: { code: 'p2' } },
  { query: Q.subjects('route', 'label', Q.param('labels')).under('leg'), params: { labels: ['r1', 'r3*', 'main'] } },
  { query: Q.occurrences('leg', atP0).reaching(), params: {} },
  { query: Q.occurrences('leg', atD).reaching().up('region'), params: {} },
  { query: Q.occurrences('leg', atP0).direct(), params: {} },
  { query: Q.into('route', atP0), params: {} },
  { query: Q.into('route', atD, 'matching'), params: {} },
  { query: Q.chains('route', Q.nodes('place', 'code', 'p3'), 2, { total: true }), params: {} },
  { query: Q.subgraph('route', Q.subjects('route'), atP0).count(), params: {} },
  { query: Q.subgraph('route', Q.subjects('route'), atD).paths(3), params: {} },
]

async function subjectPaths(doc: readonly unknown[], kind: string): Promise<number[][]> {
  const engine = new GraphQueryEngine(ATLAS, graphQueryRecords(ATLAS, doc))
  const result = await engine.run(engine.compile(Q.subjects(kind)))
  const found: number[][] = []
  if (result.ok && result.value.sort === 'subjects') {
    for await (const path of result.value.set.paths(engine.space)) {
      found.push(path)
    }
  }
  return found
}

async function overlaid(doc: readonly unknown[], seed: number): Promise<{ written: unknown[]; overlays: AtlasOverlays }> {
  const random = atlasRandom(seed)
  const routes = await subjectPaths(doc, 'route')
  const legs = await subjectPaths(doc, 'leg')
  const regions = await subjectPaths(doc, 'region')
  const places = doc.flatMap((record, at) => (record && typeof record === 'object' && 'code' in record ? [at] : []))
  return atlasOverlaid(doc, set => {
    for (const path of routes) {
      if (random(2)) {
        set.set('atlas.scenic', path, true)
      }
    }
    for (const path of legs) {
      if (random(3)) {
        set.set('atlas.toll', path, random(3))
      }
    }
    for (const path of regions) {
      set.set('atlas.open', path, random(2) ? 'summer' : 'winter')
    }
    for (const place of places) {
      if (!random(3)) {
        set.set('atlas.closed', [place], true)
      }
    }
  })
}

describe.skipIf(!native)('the native engine against the TypeScript one, with overlays', () => {
  it.each(Array.from({ length: 21 }, (_, seed) => seed))('answers alike, seed %i', async seed => {
    if (!native) {
      return
    }
    const doc = seed === 0 ? atlas() : randomAtlas(seed, true)
    const { written, overlays } = await overlaid(doc, seed)
    const host = { overlays, unresolvedOverlays: ['atlas.closed'] }
    const expected = new GraphQueryEngine(ATLAS, graphQueryRecords(ATLAS, written), host)
    const found = new GraphQueryNativeEngine(native, ATLAS, new TextEncoder().encode(JSON.stringify(written)), host)
    const compare = async () => {
      for (const { query, params } of atlasQueries) {
        const reference = await expected.run(expected.compile(query), { params })
        const answer = await found.run(found.compile(query), { params })
        expect(comparedNative(answer), JSON.stringify(query.node)).toEqual(compared(reference))
      }
    }
    await compare()
    const [route] = await subjectPaths(doc, 'route')
    if (route) {
      overlays.set('atlas.scenic', route, true)
    }
    await compare()
  })
})

describe.skipIf(!native)('the native engine on edge cases', () => {
  const nested = (depth: number): unknown => (depth ? { inner: nested(depth - 1) } : 'leaf')

  it.each([
    ['a dangling step', [12, { is: 'stop', place: 3, next: [99] }]],
    ['a negative step', [12, { is: 'stop', place: 3, next: [-1] }]],
    ['a dangling place', [12, { is: 'stop', place: 99 }]],
    ['a deeply nested extra member', [1, { is: 'place', code: 'A', extra: nested(300) }]],
  ] as const)('answers alike over %s', async (_, [at, record]) => {
    if (!native) {
      return
    }
    const doc = randomAtlas(5)
    doc[at] = record
    const expected = new GraphQueryEngine(ATLAS, graphQueryRecords(ATLAS, doc))
    const found = new GraphQueryNativeEngine(native, ATLAS, new TextEncoder().encode(JSON.stringify(doc)))
    for (const query of [
      Q.subjects('route').under('leg'),
      Q.subjects('leg').ends().follow('at', 'place'),
      Q.reverseSteps('route', Q.nodes('stop')),
      Q.occurrences('leg', atP0).reaching(),
    ]) {
      const reference = await expected.run(expected.compile(query))
      const answer = await found.run(found.compile(query))
      expect(comparedNative(answer)).toEqual(compared(reference))
    }
  })

  it.each([true, false])('answers alike over empty strings, with them: %s', async withEmpty => {
    if (!native) {
      return
    }
    const doc = randomAtlas(9)
    let emptied = 0
    for (const [at, record] of doc.entries()) {
      if (withEmpty && record && typeof record === 'object' && 'is' in record && emptied++ % 2) {
        if (record.is === 'place') {
          doc[at] = { ...record, code: '' }
        }
        if (record.is === 'route') {
          doc[at] = { ...record, label: '' }
        }
      }
    }
    const expected = new GraphQueryEngine(ATLAS, graphQueryRecords(ATLAS, doc))
    const found = new GraphQueryNativeEngine(native, ATLAS, new TextEncoder().encode(JSON.stringify(doc)))
    for (const { query, params } of [
      { query: Q.named('place', 'code', ''), params: {} },
      { query: Q.named('place', 'code', Q.param('codes')), params: { codes: ['', 'p1', 'none'] } },
      { query: Q.named('route', 'label', 'r1').listers('starts', 'stop'), params: {} },
      { query: Q.nodes('place', 'code', '*'), params: {} },
      { query: Q.nodes('place', 'code', '?*'), params: {} },
      { query: Q.nodes('place', 'code', Q.param('codes')), params: { codes: ['', 'p1', 'none'] } },
      { query: Q.subjects('route', 'label', Q.param('labels')).under('leg'), params: { labels: ['', 'r*'] } },
      { query: Q.into('route', atP0, 'matching'), params: {} },
      { query: Q.into('route', Q.nodes('place', 'code', '').listers('at', 'stop'), 'matching'), params: {} },
      { query: Q.chains('route', Q.nodes('place'), 3, { together: true, entry: 'matching' }), params: {} },
    ]) {
      const reference = await expected.run(expected.compile(query), { params })
      const answer = await found.run(found.compile(query), { params })
      expect(comparedNative(answer), JSON.stringify(query.node)).toEqual(compared(reference))
    }
  })

  it('reads limits past any number, and a budget below any', async () => {
    if (!native) {
      return
    }
    const doc = randomAtlas(5)
    const expected = new GraphQueryEngine(ATLAS, graphQueryRecords(ATLAS, doc))
    const found = new GraphQueryNativeEngine(native, ATLAS, new TextEncoder().encode(JSON.stringify(doc)))
    const limits = { maxDepth: Infinity, maxNodes: Infinity, maxParamValues: Infinity }
    const query = Q.subjects('leg').ends()
    for (const options of [{ limits }, { budget: -Infinity }, { memoryLimit: -Infinity }, { budget: Number.NaN }]) {
      const reference = await expected.run(expected.compile(query, limits), options)
      const answer = await found.run(found.compile(query, limits), options)
      expect(comparedNative(answer)).toEqual(compared(reference))
    }
  })

  it('answers over the overlays as they stand after runs asked together', async () => {
    if (!native) {
      return
    }
    const doc = randomAtlas(7, true)
    const { written, overlays } = await overlaid(doc, 7)
    const found = new GraphQueryNativeEngine(native, ATLAS, new TextEncoder().encode(JSON.stringify(written)), {
      overlays,
    })
    const expected = new GraphQueryEngine(ATLAS, graphQueryRecords(ATLAS, written), { overlays })
    const scenicRoutes = Q.subjects('route').where(scenic)
    const tolled = Q.subjects('leg').where(toll.exists())
    const [route, ...routes] = await subjectPaths(doc, 'route')
    const askedNative = [found.run(found.compile(scenicRoutes))]
    const askedTs = [expected.run(expected.compile(scenicRoutes))]
    for (const path of routes) {
      overlays.set('atlas.scenic', path, true)
    }
    askedNative.push(found.run(found.compile(tolled)))
    askedTs.push(expected.run(expected.compile(tolled)))
    const answers = await Promise.all(askedNative)
    const references = await Promise.all(askedTs)
    expect(answers.map(comparedNative)).toEqual(references.map(compared))
    if (route) {
      overlays.set('atlas.scenic', route, true)
    }
    const reference = await expected.run(expected.compile(scenicRoutes))
    expect(comparedNative(await found.run(found.compile(scenicRoutes)))).toEqual(compared(reference))
  })
})
