import { describe, expect, it } from 'vitest'

import { RICH_SBOM_HEADER, RICH_SBOM_SPEC } from '../format/document.js'
import { GRAPH_QUERY_LIMITS, GraphQueryError, Q, type GraphPathListing } from './graph-query.js'
import { ATLAS, ATLAS_HEADER, atlas, atlasOverlaid, atlasRandom, randomAtlas } from '../testing/test-atlas-docs.js'
import { listedNodes, queryEngine, subjectPaths, universeNodes, valueOf } from '../testing/test-query.js'
import { pathStates, referencePaths } from '../testing/test-paths-reference.js'
import { answered, dependencyLayers, memberLayers, randomModules, shortBesideLong, withoutUniverse } from '../testing/test-utils.js'
import {
  compareChains,
  crossingPaths,
  fieldsAt,
  groupWalk,
  routeWalk,
  sourcePaths,
  stepEdges,
  stepsReference,
  transposed,
} from '../testing/test-walk-reference.js'

import type {
  GraphChains,
  GraphQueryEngine,
  GraphQueryHost,
  GraphQueryNode,
  GraphQuerySort,
  GraphQueryValue,
  GraphRunOptions,
  GraphSetOperation,
  NodesExpr,
  QueryExpr,
} from './graph-query.js'

// A brings in B and C, both bring in D, and C also x itself. D reaches x
// through y in its main group, and directly in its test group.
const MODULES: unknown[] = [
  RICH_SBOM_HEADER,
  { type: 'package', id: 'x@1' },
  { type: 'package', id: 'y@1' },
  { type: 'dependency', package: 1 },
  { type: 'dependency', package: 2, dependsOn: [3] },
  { type: 'dependency', member: 16 },
  { type: 'dependency', member: 14 },
  { type: 'dependency', member: 15 },
  { type: 'dependencyGroup', name: 'main', direct: [4] },
  { type: 'dependencyGroup', name: 'test', direct: [3] },
  { type: 'dependencyGroup', name: 'main', direct: [5] },
  { type: 'dependencyGroup', name: 'main', direct: [5, 3] },
  { type: 'dependencyGroup', name: 'main', direct: [6, 7] },
  { type: 'member', key: 'A', dependencyGroups: [12] },
  { type: 'member', key: 'B', dependencyGroups: [10] },
  { type: 'member', key: 'C', dependencyGroups: [11] },
  { type: 'member', key: 'D', dependencyGroups: [8, 9] },
  { type: 'workspace', root: 13, members: [13, 14, 15, 16] },
  { type: 'producer', tool: 't', workspaces: [17] },
]

function memberKeys(doc: readonly unknown[]): string[] {
  return doc.flatMap(record =>
    typeof record === 'object' && record !== null && 'type' in record && record.type === 'member' &&
    'key' in record && typeof record.key === 'string'
      ? [record.key]
      : [],
  )
}

const X = Q.named('package', 'id', 'x@1')

async function chainsOf(
  engine: GraphQueryEngine,
  query: QueryExpr<'chains'>,
  options: GraphRunOptions = {},
): Promise<{ chains: readonly GraphChains[]; steps: number }> {
  const { value, steps } = await valueOf(engine, query, 'chains', options)
  return { chains: value.chains, steps }
}

function totals(chains: readonly GraphChains[]): [number | undefined, bigint | undefined][] {
  return chains.map(({ into, total }) => [into, total === undefined ? undefined : BigInt(total)])
}

function segmentCount(chains: readonly GraphChains[]): number {
  return chains.reduce((sum, { paths }) => sum + paths.reduce((all, path) => all + path.length, 0), 0)
}

describe('paths per crossing target', () => {
  it('counts each member’s paths through the members it brings in, into all their groups', async () => {
    const { chains } = await chainsOf(queryEngine(RICH_SBOM_SPEC, MODULES), Q.chains('group', X, 1, { total: true }))
    expect(totals(chains)).toEqual([
      [13, 5n],
      [14, 2n],
      [15, 3n],
      [16, 2n],
    ])
  })

  it('enters only the group of the same name under the other entry rule', async () => {
    const { chains } = await chainsOf(queryEngine(RICH_SBOM_SPEC, MODULES), Q.chains('group', X, 1, { total: true, entry: 'matching' }))
    expect(totals(chains)).toEqual([
      [13, 3n],
      [14, 1n],
      [15, 2n],
      [16, 2n],
    ])
  })

  it('lists every path once, as segments per member', async () => {
    const { chains } = await chainsOf(queryEngine(RICH_SBOM_SPEC, MODULES), Q.chains('group', X, 10))
    const found = chains.find(({ into }) => into === 13)?.paths ?? []
    expect(found).toHaveLength(5)
    expect(new Set(found.map(path => JSON.stringify(path))).size).toBe(5)
    expect(found).toContainEqual([
      { into: 13, source: 12, nodes: [6] },
      { into: 14, source: 10, nodes: [5] },
      { into: 16, source: 8, nodes: [4, 3] },
    ])
    expect(found).toContainEqual([
      { into: 13, source: 12, nodes: [7] },
      { into: 15, source: 11, nodes: [3] },
    ])
  })

  it('counts exactly past 2^53, and refuses to list them past the budget', async () => {
    const engine = queryEngine(RICH_SBOM_SPEC, memberLayers(80))
    const { chains } = await chainsOf(engine, Q.chains('group', X, 1, { total: true }))
    const top = Math.max(...chains.map(({ into }) => into ?? -1))
    expect(chains.find(({ into }) => into === top)?.total).toBe(2n ** 79n)
    const all = engine.compile(Q.chains('group', X, Number.MAX_SAFE_INTEGER))
    expect(await engine.run(all, { budget: 1e6 })).toMatchObject({
      ok: false,
      error: { kind: 'steps', message: expect.stringMatching(/^The first paths need up to/) },
    })
  })

  it('lists paths across members in steps linear in their size', async () => {
    const perSegment = async (layers: number) => {
      const doc = memberLayers(layers)
      const first = await chainsOf(queryEngine(RICH_SBOM_SPEC, doc), Q.chains('group', X, 1))
      const { chains, steps } = await chainsOf(queryEngine(RICH_SBOM_SPEC, doc), Q.chains('group', X, 2 ** (layers - 1)))
      const top = chains.reduce((most, chain) => ((chain.into ?? -1) > (most.into ?? -1) ? chain : most))
      expect(top.paths).toHaveLength(2 ** (layers - 1))
      expect(top.paths.every(path => path.length === layers)).toBe(true)
      return (steps - first.steps) / (segmentCount(chains) - segmentCount(first.chains))
    }
    expect(await perSegment(8)).toBeLessThan(2 * (await perSegment(4)))
  })
})

describe('paths per crossing target, against brute force', () => {
  // Two members' groups walk the same roots; one crosses into the other.
  const sharedRoots: unknown[] = [
    RICH_SBOM_HEADER,
    { type: 'package', id: 'x@1' },
    { type: 'package', id: 't@1' },
    { type: 'package', id: 'y@1' },
    { type: 'dependency', package: 1, dependsOn: [5, 6, 8] },
    { type: 'dependency', package: 1, dependsOn: [7] },
    { type: 'dependency', package: 3, dependsOn: [7] },
    { type: 'dependency', member: 12 },
    { type: 'dependency', package: 2 },
    { type: 'dependencyGroup', name: 'main', direct: [4] },
    { type: 'dependencyGroup', name: 'main', direct: [4] },
    { type: 'member', key: 'a', dependencyGroups: [9] },
    { type: 'member', key: 'b', dependencyGroups: [10] },
    { type: 'workspace', root: 11, members: [11, 12] },
    { type: 'producer', tool: 't', workspaces: [13] },
  ]

  it.each(['all', 'matching'] as const)('keeps each source apart across a crossing, entering %s', async entry => {
    const walk = groupWalk(sharedRoots)
    const engine = queryEngine(RICH_SBOM_SPEC, sharedRoots)
    const expected = crossingPaths(walk, walk.naming(2), entry)
    expect([...expected.counts]).toEqual([
      [11, 3n],
      [12, 1n],
    ])
    const { chains } = await chainsOf(engine, Q.chains('group', Q.named('package', 'id', 't@1'), 10, { entry, total: true }))
    expect(totals(chains)).toEqual([...expected.counts])
    for (const [into] of expected.counts) {
      expect(chains.find(chain => chain.into === into)?.paths).toEqual(expected.list(into, 10).sort(compareChains))
    }
  })

  it.each(Array.from({ length: 150 }, (_, seed) => seed + 1))(
    'counts them, and lists the first k in canonical order, seed %i',
    async seed => {
      const doc = randomModules(seed)
      const walk = groupWalk(doc)
      const engine = queryEngine(RICH_SBOM_SPEC, doc)
      for (const entry of ['all', 'matching'] as const) {
        for (const pkg of [1, 2, 3]) {
          const target = Q.named('package', 'id', `p${pkg - 1}@1`)
          const expected = crossingPaths(walk, walk.naming(pkg), entry)
          const counted = await chainsOf(engine, Q.chains('group', target, 1, { entry, total: true }))
          expect(totals(counted.chains)).toEqual([...expected.counts].sort(([a], [b]) => a - b))
          const listable = [...expected.counts.entries()].filter(([, count]) => count <= 200n).map(([into]) => into)
          const all = new Map(listable.map(into => [into, expected.list(into, 201).sort(compareChains)]))
          for (const k of [1, 3, 10]) {
            const query = Q.chains('group', target, k, { entry })
            const { chains, steps } = await chainsOf(engine, query)
            for (const [into, paths] of all) {
              expect(chains.find(chain => chain.into === into)?.paths).toEqual(paths.slice(0, k))
            }
            if (chains.length) {
              expect(await engine.run(engine.compile(query), { budget: steps - 1 })).toMatchObject({
                ok: false,
                error: { message: expect.stringMatching(/^The first paths need up to/) },
              })
            }
          }
          if (listable.length && listable.length === expected.counts.size) {
            const { chains } = await chainsOf(engine, Q.chains('group', target, 10, { entry, together: true }))
            const first = [...all.values()].flat().sort(compareChains).slice(0, 10)
            expect(chains).toEqual([{ target: pkg, paths: first }])
          }
        }
      }
    },
  )
})

async function engineOf(
  doc: readonly unknown[],
  closed: readonly number[] = [],
): Promise<GraphQueryEngine> {
  const { written, overlays } = await atlasOverlaid(doc, set => {
    set.set('atlas.scenic', [16, 14, 12], true)
    for (const place of closed) {
      set.set('atlas.closed', [place], true)
    }
  })
  return queryEngine(ATLAS, written, { overlays, unresolvedOverlays: ['atlas.closed'] })
}

async function answer(
  engine: GraphQueryEngine,
  query: QueryExpr<GraphQuerySort>,
): Promise<{ value: GraphQueryValue; caveat: readonly number[] }> {
  return answered(await engine.run(engine.compile(query)))
}

const AT_D = Q.nodes('place', 'code', 'D').listers('at', 'stop')

describe('queries over a spec of another format', () => {
  it('answers per region, through transfers, with the unmapped stops passed', async () => {
    const intos = async (engine: GraphQueryEngine, query: QueryExpr<'intos'>) =>
      (await valueOf(engine, query, 'intos')).value.intos.map(({ into, reaches, unresolved }) => [
        into,
        reaches,
        [...unresolved],
      ])
    const engine = await engineOf(atlas())
    expect(await intos(engine, Q.into('route', AT_D))).toEqual([
      [14, true, [5]],
      [15, true, [5]],
    ])
    const atC = Q.nodes('place', 'code', 'C').listers('at', 'stop')
    const matching = await intos(engine, Q.into('route', atC, 'matching'))
    expect(matching.map(([, reaches]) => reaches)).toEqual([true, false])
    const closed = await engineOf(atlas(), [4])
    expect(await intos(closed, Q.into('route', AT_D))).toEqual([
      [14, true, [5, 6]],
      [15, true, [5, 6]],
    ])
  })

})

// Leaf dependencies at even positions are unresolved, so the caveat has nodes to find.
function withUnresolved(doc: readonly unknown[]): unknown[] {
  return doc.map((record, at) => {
    const fields = fieldsAt(doc, at)
    return fields.type === 'dependency' && 'package' in fields && !('dependsOn' in fields) && at % 2 === 0
      ? { ...fields, unresolved: true }
      : record
  })
}

describe('paths over a walk, against brute force', () => {
  const crossings = [undefined, 'all', 'matching'] as const
  const cases = Array.from({ length: 30 }, (_, at) => at + 1).flatMap(seed => {
    const atlasDoc = randomAtlas(seed)
    const modulesDoc = withUnresolved(randomModules(seed))
    return [
      {
        label: `atlas ${seed}`,
        engine: () => queryEngine(ATLAS, atlasDoc),
        reference: () => routeWalk(atlasDoc),
        walk: 'route',
        cross: undefined,
        sources: Q.nodes('route'),
        targets: ['p1', 'p2', 'p3'].reduce((all, code) => all.union(Q.nodes('place', 'code', code)), Q.nodes('place', 'code', 'p0')).listers('at', 'stop'),
        isUnresolved: () => false,
      },
      ...crossings.map(cross => ({
        label: `modules ${seed}, ${cross ?? 'uncrossed'}`,
        engine: () => queryEngine(RICH_SBOM_SPEC, modulesDoc),
        reference: () => groupWalk(modulesDoc),
        walk: 'group',
        cross,
        sources: cross ? Q.nodes('dependencyGroup').union(Q.nodes('member')) : Q.nodes('dependencyGroup'),
        targets: ['p1@1', 'p2@1'].reduce((all, id) => all.union(Q.nodes('package', 'id', id)), Q.nodes('package', 'id', 'p0@1')).listers('subject', 'dependency'),
        isUnresolved: (node: number) => fieldsAt(modulesDoc, node)['unresolved'] === true,
      })),
    ]
  })
  let counted = 0
  let listed = 0

  it.each(cases)('answers each selector, $label', async ({ engine: build, reference, walk, cross, sources, targets, isUnresolved }) => {
    const engine = build()
    const from = (await valueOf(engine, sources, 'nodes')).value.nodes
    const to = (await valueOf(engine, targets, 'nodes')).value.nodes
    const expected = referencePaths(reference(), from, to, cross, isUnresolved)
    const relation = Q.paths(walk, sources, targets, cross)
    const caveat = [...new Set(from.flatMap(source => expected.unresolved(source)))].sort((a, b) => a - b)

    const reaches = await valueOf(engine, relation.reaches(), 'reaches')
    expect(reaches.value.reaches).toEqual(
      from.map(source => ({ source, reaches: expected.reaches(source), unresolved: expected.unresolved(source) })),
    )
    expect(reaches.caveat).toEqual(caveat)
    expect((await valueOf(engine, relation.sources(), 'nodes')).value.nodes).toEqual(from.filter(expected.reaches))
    expect((await valueOf(engine, relation.graph(), 'graph')).value.graphs).toEqual(
      from.flatMap(source => {
        const graph = expected.graph(source)
        return graph ? [{ source, ...graph }] : []
      }),
    )
    const counts = await valueOf(engine, relation.count(), 'count')
    expect(counts.caveat).toEqual(caveat)
    const searched = from.map(source => ({ source, found: expected.counts(source, 200_000) }))
    if (searched.every(({ found }) => found)) {
      counted++
      expect(counts.value.counts.map(({ source, target, count }) => ({ source, target, count: BigInt(count) }))).toEqual(
        searched.flatMap(({ source, found }) =>
          [...(found ?? [])].sort(([a], [b]) => a - b).map(([target, count]) => ({ source, target, count })),
        ),
      )
    }
  })

  it('counts against the search for most cases', () => {
    expect(counted).toBeGreaterThan(cases.length / 2)
  })

  it.each(cases)('lists paths in path order, $label', async ({ engine: build, reference, walk, cross, sources, targets, isUnresolved }) => {
    const engine = build()
    const from = (await valueOf(engine, sources, 'nodes')).value.nodes
    const to = (await valueOf(engine, targets, 'nodes')).value.nodes
    const expected = referencePaths(reference(), from, to, cross, isUnresolved)
    const searched = from.map(source => ({ source, found: expected.listings(source, 200_000) }))
    if (!searched.every(({ found }) => found)) {
      return
    }
    listed++
    const listings = searched.flatMap(({ source, found }) =>
      [...(found ?? [])].sort(([a], [b]) => a - b).map(([target, paths]) => ({ source, target, paths })),
    )
    const relation = Q.paths(walk, sources, targets, cross)
    const states = (listing: GraphPathListing) => ({
      source: listing.source,
      target: listing.target,
      paths: listing.paths.map(path => {
        path.slice(1).forEach((segment, at) => expect(segment.source).not.toBe(path[at]?.source))
        return pathStates(path)
      }),
    })
    const all = await valueOf(engine, relation.all(), 'all')
    expect(all.value.listings.map(states)).toEqual(listings)
    for (const k of [1, 2, 3]) {
      const shortest = await valueOf(engine, relation.shortest(k), 'shortest')
      expect(shortest.value.listings.map(states)).toEqual(
        listings.map(listing => ({ ...listing, paths: listing.paths.slice(0, k) })),
      )
    }
  })

  it('lists against the search for most cases', () => {
    expect(listed).toBeGreaterThan(cases.length / 2)
  })
})

describe('each walk source’s paths, against brute force', () => {
  const cases = Array.from({ length: 40 }, (_, at) => at + 1).flatMap(seed => {
    const atlasDoc = randomAtlas(seed)
    const modulesDoc = randomModules(seed)
    return [
      {
        label: `atlas ${seed}`,
        engine: () => queryEngine(ATLAS, atlasDoc),
        reference: () => routeWalk(atlasDoc),
        walk: 'route',
        named: [0, 1, 2, 3].map(at => ({ at: at + 1, nodes: Q.nodes('place', 'code', `p${at}`).listers('at', 'stop') })),
      },
      {
        label: `modules ${seed}`,
        engine: () => queryEngine(RICH_SBOM_SPEC, modulesDoc),
        reference: () => groupWalk(modulesDoc),
        walk: 'group',
        named: [0, 1, 2].map(at => ({
          at: at + 1,
          nodes: Q.nodes('package', 'id', `p${at}@1`).listers('subject', 'dependency'),
        })),
      },
    ]
  })

  it.each(cases)('counts and lists them, $label', async ({ engine: build, reference: read, walk, named }) => {
    const engine = build()
    const reference = read()
    const sources = [...new Set(reference.intos.flatMap(into => reference.enter(into)))]
    for (const { at, nodes } of named) {
      const graphs = Q.subgraph(walk, Q.subjects(walk), nodes)
      const counted = (await valueOf(engine, graphs.count(), 'counts')).value.counts
      const listed = (await valueOf(engine, graphs.allPaths(), 'paths')).value.paths
      const expected = new Map(sources.map(from => [from, sourcePaths(reference, from, reference.naming(at))]))
      const reaching = sources.filter(from => expected.get(from)?.count).sort((a, b) => a - b)
      expect(counted.map(each => each.source).sort((a, b) => a - b)).toEqual(reaching)
      expect(listed.every(each => reaching.includes(each.source))).toBe(true)
      for (const [from, { count, list }] of expected) {
        expect(BigInt(counted.find(each => each.source === from)?.count ?? 0), `source ${from}`).toBe(count)
        if (count <= 1000n) {
          const paths = listed.filter(each => each.source === from).map(({ path }) => path.join())
          expect(paths.sort(), `source ${from}`).toEqual(list(1000).map(path => path.join()).sort())
        }
      }
    }
  })
})

describe('the query language over a spec of another format', () => {
  it('finds subjects by their anchor’s identity', async () => {
    const engine = await engineOf(atlas())
    const { value } = await answer(engine, Q.subjects('route', 'label', 'main'))
    expect(await subjectPaths(value)).toEqual([
      [16, 14, 11],
      [16, 15, 13],
    ])
  })

  it('finds where walks reach nodes, through transfers', async () => {
    const engine = await engineOf(atlas())
    const reaching = Q.occurrences('leg', AT_D).reaching()
    const { value, caveat } = await answer(engine, reaching)
    expect(await subjectPaths(value)).toEqual([
      [16, 14, 11, 6],
      [16, 15, 13, 9],
      [16, 15, 13, 6],
    ])
    expect(caveat).toEqual([5])
    const regions = await answer(engine, reaching.up('region'))
    expect(await subjectPaths(regions.value)).toEqual([
      [16, 14],
      [16, 15],
    ])
  })

  it('counts the stops at a place the host closed as unresolved', async () => {
    const engine = await engineOf(atlas(), [2])
    const { caveat } = await answer(
      engine,
      Q.occurrences('leg', AT_D).reaching(),
    )
    expect(caveat).toEqual([5, 7])
  })

  it('filters by an overlay on the subjects above', async () => {
    const engine = await engineOf(atlas())
    const scenic = Q.overlay('atlas.scenic').exists().on('route')
    const legs = await answer(engine, Q.subjects('leg').where(scenic))
    expect(await subjectPaths(legs.value)).toEqual([
      [16, 14, 12, 8],
      [16, 14, 12, 5],
    ])
    const others = await answer(engine, Q.subjects('leg').where(scenic.not()))
    expect(others.value.sort === 'subjects' && others.value.set.complemented)
      .toBe(true)
    expect((await subjectPaths(others.value)).length).toBe(5)
    const places = await answer(
      engine,
      Q.subjects('leg').where(scenic).ends().follow('at'),
    )
    expect(places.value).toMatchObject({ sort: 'nodes', nodes: [1, 3] })
  })

  it('names the nodes only some subjects end in, from all but them', async () => {
    const engine = await engineOf(atlas())
    const alt = Q.subjects('route', 'label', 'alt').under('leg')
    const onlyAlt = Q.subjects('leg').except(alt).ends().follow('at')
    const { value, caveat } = await answer(
      engine,
      Q.nodes('place').except(onlyAlt),
    )
    expect(value).toMatchObject({ sort: 'nodes', nodes: [3] })
    expect(caveat).toEqual([5])
  })

  it('answers alike after runs that ran out of budget', async () => {
    const engine = await engineOf(atlas())
    const alt = Q.subjects('route', 'label', 'alt').under('leg')
    const query = Q.nodes('place').except(
      Q.subjects('leg').except(alt).ends().follow('at'),
    )
    const plan = engine.compile(query)
    let budget = 1
    for (;;) {
      const result = await engine.run(plan, { budget })
      if (result.ok || budget > 10_000) {
        break
      }
      expect(result.error.kind).toBe('steps')
      budget++
    }
    expect(budget).toBeGreaterThan(1)
    expect(budget).toBeLessThan(10_000)
    const first = answered(await engine.run(plan))
    const again = answered(await engine.run(plan))
    expect(again.value).toEqual(first.value)
    expect(again.caveat).toEqual(first.caveat)
    expect(first.value).toMatchObject({ sort: 'nodes', nodes: [3] })
  })

  it('lists each region’s first paths to a place, shortest first', async () => {
    const engine = await engineOf(atlas())
    const D = Q.nodes('place', 'code', 'D')
    const walk = routeWalk(atlas())
    const reference = crossingPaths(walk, walk.naming(4), 'all')
    const expected = [...reference.counts].sort(([a], [b]) => a - b).map(([into, total]) => ({
      target: 4,
      into,
      paths: reference.list(into, 1000).sort(compareChains).slice(0, 1),
      total,
    }))
    const perInto = (await answer(engine, Q.chains('route', D, 1, { total: true }))).value
    expect(expected.length).toBeGreaterThan(0)
    expect(perInto).toEqual({ sort: 'chains', chains: expected })
    const together = (await answer(engine, Q.chains('route', D, 10, { together: true }))).value
    expect(together.sort === 'chains' && together.chains.map(({ into, total }) => [into, total])).toEqual([
      [undefined, undefined],
    ])
    expect(await engine.run(engine.compile(Q.chains('route', D, 10)), { budget: 60 })).toMatchObject({
      ok: false,
      error: { kind: 'steps', message: expect.stringMatching(/steps/) },
    })
    expect(() => engine.compile(Q.chains('route', D, 0))).toThrow(GraphQueryError)
  })

  it('counts and lists paths, and answers per region', async () => {
    const engine = await engineOf(atlas())
    const graphs = Q.subgraph('route', Q.subjects('route'), AT_D)
    expect((await answer(engine, graphs.count())).value).toEqual({
      sort: 'counts',
      counts: [
        { source: 11, count: 1 },
        { source: 13, count: 1 },
      ],
    })
    expect((await answer(engine, graphs.paths(5))).value).toEqual({
      sort: 'paths',
      paths: [
        { source: 11, path: [8, 7, 6] },
        { source: 13, path: [9, 6] },
      ],
    })
    const intos = (await answer(engine, Q.into('route', AT_D))).value
    expect(
      intos.sort === 'intos' && intos.intos.map(({ into, reaches }) => [into, reaches]),
    ).toEqual([
      [14, true],
      [15, true],
    ])
  })

  it('binds a value once for a query to reuse', async () => {
    const engine = await engineOf(atlas())
    const query = Q.let('alt', Q.subjects('route', 'label', 'alt'), alt =>
      alt.under('leg').up('route').intersect(alt),
    )
    expect(await subjectPaths((await answer(engine, query)).value)).toEqual([
      [16, 14, 12],
    ])
  })

  it('refuses a query the spec cannot answer', async () => {
    const engine = await engineOf(atlas())
    expect(() => engine.compile(Q.subjects('package'))).toThrow(GraphQueryError)
    expect(() =>
      engine.compile(Q.subjects('leg').where(Q.overlay('atlas.fare').exists())),
    ).toThrow(GraphQueryError)
  })

  it('refuses a host mark its registry lacks when the engine is built', async () => {
    const { written, overlays } = await atlasOverlaid(atlas(), () => {})
    const build = (host: GraphQueryHost) => () => queryEngine(ATLAS, written, host)
    const refused = expect.objectContaining({ rule: 'overlay', message: 'No overlay atlas.closd names subjects' })
    expect(build({ overlays, unresolvedOverlays: ['atlas.closed'] })).not.toThrow()
    expect(build({ overlays, unresolvedOverlays: ['atlas.closed', 'atlas.closd'] })).toThrow(refused)
    expect(build({ unresolvedOverlays: ['atlas.closed'] })).toThrow(
      expect.objectContaining({ rule: 'overlay', message: 'The engine has no overlays, so none names atlas.closed' }),
    )
  })

  it('refuses an overlay of another subject kind than it tests', async () => {
    const engine = await engineOf(atlas())
    const scenic = Q.overlay('atlas.scenic').exists()
    expect(() => engine.compile(Q.subjects('route').where(scenic))).not.toThrow()
    expect(() => engine.compile(Q.subjects('leg').where(scenic.on('route')))).not.toThrow()
    expect(() => engine.compile(Q.subjects('leg').where(scenic))).toThrow('names route subjects, not leg')
    expect(() => engine.compile(Q.subjects('leg').where(scenic.on('region')))).toThrow('not region')
  })

  it.each([0, -1, 1.5, Number.NaN, Infinity])('refuses paths with a limit of %s', async limit => {
    const engine = await engineOf(atlas())
    const graphs = Q.subgraph('route', Q.subjects('route'), AT_D)
    expect(() => engine.compile(graphs.paths(1))).not.toThrow()
    expect(() => engine.compile(graphs.paths(limit))).toThrow('firstPaths takes a positive whole limit')
  })
})

function refusal(compile: () => unknown): string | undefined {
  try {
    compile()
  } catch (error) {
    return error instanceof GraphQueryError ? error.rule : 'not a query error'
  }
  return undefined
}

describe('the paths relation', () => {
  // A detour from C to B gives A two edges to B.
  const PARALLEL: unknown[] = [
    ATLAS_HEADER,
    { is: 'place', code: 'p0' },
    { is: 'stop', place: 1, next: [3, 4] },
    { is: 'stop', place: 1 },
    { is: 'stop', place: 1 },
    { is: 'detour', skip: 4, take: 3 },
    { is: 'route', label: 'r', starts: [2], detours: [5] },
    { is: 'region', name: 'all', routes: [6] },
    { is: 'map', title: 't', regions: [7] },
  ]

  it('counts and draws parallel edges as distinct paths', async () => {
    const engine = queryEngine(ATLAS, PARALLEL)
    const relation = Q.paths('route', Q.nodes('route'), Q.nodes('stop'))
    expect((await valueOf(engine, relation.count(), 'count')).value.counts).toEqual([
      { source: 6, target: 2, count: 1 },
      { source: 6, target: 3, count: 2 },
    ])
    expect((await valueOf(engine, relation.graph(), 'graph')).value.graphs).toEqual([
      { source: 6, states: [[6, 2], [6, 3]], edges: [[0, 1], [0, 1]] },
    ])
    const along = { source: 6, nodes: [2, 3] }
    expect((await valueOf(engine, relation.all(), 'all')).value.listings).toEqual([
      { source: 6, target: 2, paths: [[{ source: 6, nodes: [2] }]] },
      { source: 6, target: 3, paths: [[along], [along]] },
    ])
  })

  it('reads alike sources once', async () => {
    const chain = 200
    const stepsWith = async (groups: number) => {
      const doc: unknown[] = [RICH_SBOM_HEADER, { type: 'package', id: 'x@1' }]
      const first = doc.length
      for (let at = 0; at < chain; at++) {
        doc.push({ type: 'dependency', package: 1, ...(at + 1 < chain ? { dependsOn: [first + at + 1] } : {}) })
      }
      const firstGroup = doc.length
      for (let at = 0; at < groups; at++) {
        doc.push({ type: 'dependencyGroup', name: 'main', direct: [first] })
      }
      const firstMember = doc.length
      for (let at = 0; at < groups; at++) {
        doc.push({ type: 'member', key: `m${at}`, dependencyGroups: [firstGroup + at] })
      }
      const members = Array.from({ length: groups }, (_, at) => firstMember + at)
      const workspace = doc.push({ type: 'workspace', root: firstMember, members }) - 1
      doc.push({ type: 'producer', tool: 't', workspaces: [workspace] })
      const engine = queryEngine(RICH_SBOM_SPEC, doc)
      const relation = Q.paths('group', Q.nodes('dependencyGroup'), Q.nodes('dependency'))
      return (await valueOf(engine, relation.sources(), 'nodes')).steps
    }
    const [fewer, more] = [await stepsWith(20), await stepsWith(40)]
    expect(more - fewer).toBeLessThan(20 * chain)
  })

  it('keeps sources on a cycle through a crossing apart', async () => {
    // g1 reads a, which crosses through c into g2; g2 reads b, then a and c, which crosses back into g2.
    const doc: unknown[] = [
      RICH_SBOM_HEADER,
      { type: 'package', id: 'p@1' },
      { type: 'package', id: 'q@1' },
      { type: 'dependency', package: 2 },
      { type: 'dependency', package: 1, dependsOn: [5, 3] },
      { type: 'dependency', member: 10, dependsOn: [3] },
      { type: 'dependency', package: 1, dependsOn: [4, 3] },
      { type: 'dependencyGroup', name: 'main', direct: [4] },
      { type: 'dependencyGroup', name: 'main', direct: [6] },
      { type: 'member', key: 'm1', dependencyGroups: [7] },
      { type: 'member', key: 'm2', dependencyGroups: [8] },
      { type: 'workspace', root: 9, members: [9, 10] },
      { type: 'producer', tool: 't', workspaces: [11] },
    ]
    const engine = queryEngine(RICH_SBOM_SPEC, doc)
    const targets = Q.nodes('package', 'id', 'q@1').listers('subject', 'dependency')
    for (const cross of ['all', 'matching'] as const) {
      const relation = Q.paths('group', Q.nodes('dependencyGroup'), targets, cross)
      const expected = referencePaths(groupWalk(doc), [7, 8], [3], cross, () => false)
      expect((await valueOf(engine, relation.count(), 'count')).value.counts).toEqual([
        { source: 7, target: 3, count: 5 },
        { source: 8, target: 3, count: 3 },
      ])
      expect([7, 8].map(source => expected.counts(source, 10_000)?.get(3))).toEqual([5n, 3n])
      expect((await valueOf(engine, relation.graph(), 'graph')).value.graphs).toEqual(
        [7, 8].map(source => ({ source, ...expected.graph(source) })),
      )
      expect(
        (await valueOf(engine, relation.all(), 'all')).value.listings.map(({ source, paths }) => ({
          source,
          paths: paths.map(pathStates),
        })),
      ).toEqual([7, 8].map(source => ({ source, paths: expected.listings(source, 10_000)?.get(3) })))
    }
  })

  it('lists paths through parallel entries side by side', async () => {
    // The group reads 7 as 6, so 8 has two entries to 6, which reaches 3 through 4 and through 5.
    const doc: unknown[] = [
      RICH_SBOM_HEADER,
      { type: 'package', id: 't@1' },
      { type: 'package', id: 'p@1' },
      { type: 'dependency', package: 1 },
      { type: 'dependency', package: 2, dependsOn: [3] },
      { type: 'dependency', package: 2, dependsOn: [3] },
      { type: 'dependency', package: 2, dependsOn: [4, 5] },
      { type: 'dependency', package: 2 },
      { type: 'dependency', package: 2, dependsOn: [6, 7] },
      { type: 'replacement', from: 7, to: 6 },
      { type: 'dependencyGroup', name: 'main', direct: [8], replacements: [9] },
      { type: 'member', key: 'm', dependencyGroups: [10] },
      { type: 'workspace', root: 11, members: [11] },
      { type: 'producer', tool: 't', workspaces: [12] },
    ]
    const engine = queryEngine(RICH_SBOM_SPEC, doc)
    const relation = Q.paths('group', Q.nodes('dependencyGroup'), Q.nodes('package', 'id', 't@1').listers('subject', 'dependency'))
    const [c, d] = [[8, 6, 4, 3], [8, 6, 5, 3]].map(nodes => [{ source: 10, nodes }])
    expect((await valueOf(engine, relation.all(), 'all')).value.listings).toEqual([{ source: 10, target: 3, paths: [c, c, d, d] }])
    expect((await valueOf(engine, relation.shortest(3), 'shortest')).value.listings).toEqual([
      { source: 10, target: 3, paths: [c, c, d] },
    ])
  })

  it('refuses what its walk does not take', () => {
    const atlasEngine = queryEngine(ATLAS, PARALLEL)
    const modulesEngine = queryEngine(RICH_SBOM_SPEC, MODULES)
    const route = (sources: NodesExpr, targets: NodesExpr, cross?: 'all') =>
      refusal(() => atlasEngine.compile(Q.paths('route', sources, targets, cross).count()))
    expect(route(Q.nodes('route'), Q.nodes('stop'))).toBeUndefined()
    expect(route(Q.nodes('region'), Q.nodes('stop'), 'all')).toBeUndefined()
    expect(route(Q.nodes('region'), Q.nodes('stop'))).toBe('sort')
    expect(route(Q.nodes('stop'), Q.nodes('stop'))).toBe('sort')
    expect(route(Q.nodes('route'), Q.nodes('place'))).toBe('sort')
    expect(refusal(() => atlasEngine.compile(Q.paths('route', Q.nodes('route'), Q.nodes('stop'))))).toBe('sort')
    expect(refusal(() => atlasEngine.compile({ op: 'count', input: Q.nodes('stop').node }))).toBe('sort')
    const relation = Q.paths('route', Q.nodes('route'), Q.nodes('stop'))
    expect(refusal(() => atlasEngine.compile({ op: 'shortest', input: relation.node }))).toBe('limit')
    expect(refusal(() => atlasEngine.compile(relation.shortest(0)))).toBe('limit')
    expect(refusal(() => atlasEngine.compile(relation.shortest(1.5)))).toBe('limit')
    expect(refusal(() => atlasEngine.compile({ op: 'all', input: Q.nodes('stop').node }))).toBe('sort')
    const subgraph = Q.subgraph('route', Q.subjects('route'), Q.nodes('stop')).node
    expect(refusal(() => atlasEngine.compile({ op: 'shortest', input: subgraph, k: 2 }))).toBe('limit')
    expect(
      refusal(() =>
        modulesEngine.compile(Q.paths('unreached', Q.nodes('workspace'), Q.nodes('dependency'), 'all').count()),
      ),
    ).toBe('spec')
  })
})

describe('node operators', () => {
  const nodesOf = async (engine: GraphQueryEngine, query: NodesExpr, params = {}) =>
    listedNodes((await valueOf(engine, query, 'nodes', { params })).value)

  it('match a glob of any run and one code point, every other character as itself', async () => {
    const codes = ['ab', 'axb', 'a*b', 'a?b', 'a\\b', 'a\\xb', 'a\u{1F600}b', '[ab]', 'a', '']
    const engine = queryEngine(ATLAS, [ATLAS_HEADER, ...codes.map(code => ({ is: 'place', code }))])
    const matched = async (glob: string) => (await nodesOf(engine, Q.nodes('place', 'code', glob))).map(at => codes[at - 1])
    expect(await matched('a?b')).toEqual(['axb', 'a*b', 'a?b', 'a\\b', 'a\u{1F600}b'])
    expect(await matched('a*b')).toEqual(['ab', 'axb', 'a*b', 'a?b', 'a\\b', 'a\\xb', 'a\u{1F600}b'])
    expect(await matched('a\\*b')).toEqual(['a\\b', 'a\\xb'])
    expect(await matched('a\\?b')).toEqual(['a\\xb'])
    expect(await matched('[ab]')).toEqual(['[ab]'])
    expect(await matched('*')).toEqual(codes)
    expect(await matched('?')).toEqual(['a'])
  })

  it('match nothing for a node without the field, or for no values', async () => {
    const doc = [RICH_SBOM_HEADER, { type: 'producer', tool: 't' }, { type: 'producer', tool: 't', source: 's' }]
    const engine = queryEngine(RICH_SBOM_SPEC, doc)
    expect(await nodesOf(engine, Q.nodes('producer', 'source', '*'))).toEqual([2])
    expect(await nodesOf(engine, Q.named('producer', 'source', ''))).toEqual([])
    expect(await nodesOf(engine, Q.nodes('producer', 'tool', Q.param('tools')), { tools: [] })).toEqual([])
    expect(await nodesOf(engine, Q.named('producer', 'tool', Q.param('tools')), { tools: [] })).toEqual([])
  })

  it('follow a slot from each kind that has it, to every kind it names', async () => {
    const engine = queryEngine(ATLAS, atlas())
    expect(await nodesOf(engine, Q.nodes('stop').follow('at'))).toEqual([1, 2, 3, 4, 14])
    expect(await nodesOf(engine, Q.nodes('stop').follow('at').follow('routes'))).toEqual([11, 12])
    expect(await nodesOf(engine, Q.nodes('stop').union(Q.nodes('route')).follow('next'))).toEqual([6, 7])
  })

  it('refuse what no static kind of the input has', async () => {
    const engine = queryEngine(ATLAS, atlas())
    const refused = (query: GraphQueryNode | NodesExpr, rule: string, message: string) =>
      expect(() => engine.compile(query), message).toThrow(expect.objectContaining({ rule, message }))
    const code = { arg: 'literal', value: 'A' } as const
    refused({ op: 'nodes', kind: 'place', field: 'name', match: code }, 'spec', 'Kind place has no field name')
    refused({ op: 'nodes', kind: 'place', field: 'code' }, 'sort', 'nodes takes field and match together')
    refused({ op: 'nodes', kind: 'place', match: code }, 'sort', 'nodes takes field and match together')
    refused(Q.nodes('place').follow('at'), 'spec', 'No kind of {place} has slot at')
    refused(Q.nodes('stop').follow('at').follow('next'), 'spec', 'No kind of {place, region} has slot next')
    refused(Q.nodes('stop').intersect(Q.nodes('route')).follow('next'), 'spec', 'No kind of {} has slot next')
    refused(Q.subjects('leg').ends().follow('routes'), 'spec', 'No kind of {stop} has slot routes')
    refused(Q.steps('route', Q.nodes('place')).follow('routes'), 'spec', 'No kind of {stop} has slot routes')
    refused(Q.nodes('place').listers('next', 'route'), 'spec', 'Kind route has no slot next')
    expect(() => engine.compile(Q.nodes('stop').except(Q.nodes('route')).follow('next'))).not.toThrow()
    for (const depth of [0, -1, 1.5, Number.NaN, Infinity]) {
      refused(Q.steps('route', Q.nodes('stop'), depth), 'limit', `steps takes a positive whole depth, not ${depth}`)
      refused(Q.reverseSteps('route', Q.nodes('stop'), depth), 'limit', `reverseSteps takes a positive whole depth, not ${depth}`)
    }
  })

  const walks = Array.from({ length: 20 }, (_, at) => at + 1).flatMap(seed => [
    {
      label: `atlas ${seed}`,
      seed,
      spec: ATLAS,
      doc: randomAtlas(seed),
      walk: 'route',
      type: 'is',
      kind: 'stop',
      step: 'next',
      anchor: { kind: 'place', field: 'code', slot: 'at', member: 'place' },
    },
    {
      label: `modules ${seed}`,
      seed,
      spec: RICH_SBOM_SPEC,
      doc: randomModules(seed),
      walk: 'group',
      type: 'type',
      kind: 'dependency',
      step: 'dependsOn',
      anchor: { kind: 'package', field: 'id', slot: 'subject', member: 'package' },
    },
  ])

  it.each(walks)('step as composed edges, seeds reached included, $label', async ({ seed, spec, doc, walk, type, kind, step, anchor }) => {
    const engine = queryEngine(spec, doc)
    const forward = stepEdges(doc, type, kind, step)
    const backward = transposed(forward)
    const field = (at: number, name: string) => fieldsAt(doc, at)[name]
    const anchors = doc.flatMap((_, at) => (field(at, type) === anchor.kind ? [at] : []))
    const seedsAt = Q.nodes(anchor.kind, anchor.field, Q.param('anchors')).listers(anchor.slot, kind)
    const random = atlasRandom(seed)
    for (let pick = 0; pick < 4; pick++) {
      const chosen = anchors.filter(() => random(2) === 0)
      const seeds = [...forward.keys()].filter(node => chosen.includes(Number(field(node, anchor.member))))
      const params = { anchors: chosen.map(at => String(field(at, anchor.field))) }
      for (const depth of [1, 2, 3, undefined]) {
        const reference = (edges: Map<number, number[]>) => stepsReference(edges, seeds, depth ?? Infinity, doc.length)
        const label = `seeds ${seeds.join()}, depth ${depth}`
        expect(await nodesOf(engine, Q.steps(walk, seedsAt, depth), params), label).toEqual(reference(forward))
        expect(await nodesOf(engine, Q.reverseSteps(walk, seedsAt, depth), params), label).toEqual(reference(backward))
      }
    }
  })

  it('pass every unresolved node to what reaches a node, and those reached to what a node reaches', async () => {
    const engine = queryEngine(ATLAS, atlas())
    const atA = Q.nodes('place', 'code', 'A').listers('at', 'stop')
    expect((await answer(engine, Q.reverseSteps('route', atA))).caveat).toEqual([5])
    expect((await answer(engine, Q.steps('route', atA))).caveat).toEqual([])
    expect((await answer(engine, Q.steps('route', Q.nodes('stop')))).caveat).toEqual([5])
  })
})

describe('universes of all-but answers, held without listing them', () => {
  const uses = Q.subjects('group').under('use')
  const tests = Q.subjects('group', 'name', 'test').under('use')
  const ends = uses.except(tests).ends()
  const packages = (set: typeof uses) => set.ends().follow('subject')
  const queries = {
    ends,
    follow: ends.follow('subject'),
    listers: ends.listers('dependsOn', 'dependency'),
    onlyTest: packages(tests).except(packages(uses.except(tests))),
    neverTest: packages(uses.except(tests)).except(packages(tests)),
  }
  // The documents name every group main or test, so these list the same nodes without a universe.
  const mains = Q.subjects('group', 'name', 'main').under('use')
  const withPlain: [NodesExpr, NodesExpr][] = [
    [queries.ends, mains.ends()],
    [queries.follow, mains.ends().follow('subject')],
    [queries.listers, mains.ends().listers('dependsOn', 'dependency')],
    [queries.onlyTest, packages(tests).except(packages(mains))],
    [queries.neverTest, packages(mains).except(packages(tests))],
  ]

  it.each(Array.from({ length: 100 }, (_, seed) => seed + 1))(
    'hold what they list and answer as listed, seed %i',
    async seed => {
      const doc = randomModules(seed)
      const fresh = () => queryEngine(RICH_SBOM_SPEC, doc)
      for (const [query, plain] of withPlain) {
        const held = fresh()
        const plan = held.compile(query)
        const probed = answered(await held.run(plan))
        const listed = fresh()
        const first = answered(await listed.run(plan))
        const expected = (await valueOf(listed, plain, 'nodes')).value
        expect(expected.complemented).toBeUndefined()
        const nodes = await listedNodes(first.value)
        expect(nodes.sort((a, b) => a - b)).toEqual([...expected.nodes].sort((a, b) => a - b))
        const again = answered(await listed.run(plan))
        expect(withoutUniverse(probed.value)).toEqual(withoutUniverse(again.value))
        expect(probed.caveat).toEqual(again.caveat)
      }
    },
  )

  it.each(['producerPackage', 'memberDependency'])(
    'end all but some %s subjects in all but the ends only those subjects reach',
    async kind => {
      const field = kind === 'producerPackage' ? 'tool' : 'key'
      for (let seed = 1; seed <= 30; seed++) {
        const doc = randomModules(seed)
        const engine = queryEngine(RICH_SBOM_SPEC, doc)
        const answer = async (query: NodesExpr) => (await valueOf(engine, query, 'nodes')).value
        const all = Q.subjects(kind)
        expect(await answer(all.except(all.except(all)).ends())).toMatchObject({ complemented: true, nodes: [] })
        const values = kind === 'producerPackage' ? ['t'] : memberKeys(doc)
        for (const dropped of values) {
          const kept = new Set<number>()
          for (const other of values.filter(value => value !== dropped)) {
            for (const node of (await answer(Q.subjects(kind, field, other).ends())).nodes) {
              kept.add(node)
            }
          }
          const dropping = (await answer(Q.subjects(kind, field, dropped).ends())).nodes
          const allBut = await answer(all.except(Q.subjects(kind, field, dropped)).ends())
          expect(allBut).toMatchObject({ complemented: true, nodes: dropping.filter(node => !kept.has(node)) })
          const every = [...new Set([...kept, ...dropping])].sort((a, b) => a - b)
          expect(allBut.universe && (await universeNodes(allBut.universe)).nodes).toEqual(every)
        }
      }
    },
  )

  const operations: readonly GraphSetOperation[] = ['union', 'intersect', 'except']

  it.each(Array.from({ length: 30 }, (_, seed) => seed + 1))(
    'combine all-but answers of different universes as their lists, seed %i',
    async seed => {
      const doc = randomModules(seed)
      const engine = queryEngine(RICH_SBOM_SPEC, doc)
      const listed = async (query: NodesExpr) => listedNodes((await valueOf(engine, query, 'nodes')).value)
      const first = Q.subjects('package', 'id', 'p1@1')
      const allBut = Q.subjects('package').except(first).ends()
      const pairs: [NodesExpr, NodesExpr][] = [
        [queries.follow, allBut],
        [Q.subjects('package').ends(), queries.follow],
        [first.ends(), queries.follow],
        [queries.follow, first.ends()],
      ]
      for (const [left, right] of pairs) {
        const lefts = new Set(await listed(left))
        const rights = new Set(await listed(right))
        const expected: Record<GraphSetOperation, number[]> = {
          union: [...new Set([...lefts, ...rights])],
          intersect: [...lefts].filter(node => rights.has(node)),
          except: [...lefts].filter(node => !rights.has(node)),
        }
        for (const operation of operations) {
          const combined = await listed(left[operation](right))
          expect(combined.sort((a, b) => a - b), operation).toEqual(expected[operation].sort((a, b) => a - b))
        }
        const twice = await listed(left.except(left.except(right)))
        expect(twice.sort((a, b) => a - b), 'except twice').toEqual(expected.intersect.sort((a, b) => a - b))
      }
    },
  )
})

describe('query results', () => {
  it('answer with what the run spent', async () => {
    const engine = await engineOf(atlas())
    const result = await engine.run(engine.compile(Q.subjects('leg').ends().follow('at')))
    expect(result.ok).toBe(true)
    expect(result.stats.steps).toBeGreaterThan(0)
    expect(result.stats.ms).toBeGreaterThanOrEqual(0)
  })

  it('fail with a result for what the query or the data rule out', async () => {
    const engine = await engineOf(atlas())
    const plan = engine.compile(Q.nodes('place', 'code', Q.param('code')))
    expect(await engine.run(plan)).toMatchObject({
      ok: false,
      error: { kind: 'query', rule: 'param', message: 'No value for $code' },
    })
    const limits = { ...GRAPH_QUERY_LIMITS, maxParamValues: 1 }
    expect(await engine.run(plan, { params: { code: ['a', 'b'] }, limits })).toMatchObject({
      ok: false,
      error: { kind: 'query', rule: 'limit' },
    })
  })

  it('refuse an eq value JSON cannot hold', async () => {
    const engine = await engineOf(atlas())
    const cyclic: unknown[] = []
    cyclic.push(cyclic)
    for (const value of [Number.NaN, Infinity, -Infinity, undefined, 1n, { limit: Infinity }, [Number.NaN], cyclic, new Date(0)]) {
      const compiled = () => engine.compile(Q.subjects('route').where(Q.overlay('atlas.scenic').eq(value)))
      expect(compiled, String(value)).toThrow(new GraphQueryError('value', 'eq takes a JSON value'))
      try {
        compiled()
      } catch (error) {
        expect(error instanceof GraphQueryError && error.rule).toBe('value')
      }
    }
    for (const value of [{ limit: 5, k: [1] }, null]) {
      const kept = engine.compile(Q.subjects('route').where(Q.overlay('atlas.scenic').eq(value)))
      expect(answered(await engine.run(kept)).value).toMatchObject({ sort: 'subjects' })
    }
    const named = engine.compile(Q.nodes('place', 'code', Q.param('equals')))
    expect(answered(await engine.run(named, { params: { equals: 'x' } })).value).toMatchObject({ sort: 'nodes' })
  })

  it('fail once the clock passes the time limit', async () => {
    const doc = memberLayers(12)
    const engine = queryEngine(RICH_SBOM_SPEC, doc)
    const plan = engine.compile(Q.chains('group', Q.nodes('package'), 10))
    const timed = await engine.run(plan, { timeLimitMs: 0 })
    expect(timed).toMatchObject({ ok: false, error: { kind: 'time' } })
    expect(answered(await engine.run(plan)).value.sort).toBe('chains')
    expect(answered(await engine.run(plan, { budget: Infinity, timeLimitMs: 60_000 })).value.sort).toBe('chains')
    expect(answered(await engine.run(plan, { budget: 1e6 + 0.5 })).value.sort).toBe('chains')
  })

  it('fail a listing the steps left cannot pay before listing it', async () => {
    const engine = queryEngine(RICH_SBOM_SPEC, dependencyLayers(80))
    const graphs = Q.subgraph('group', Q.subjects('group'), Q.nodes('package', 'id', 'x@1').listers('subject', 'dependency'))
    const budget = 1e6
    const failed = await engine.run(engine.compile(graphs.allPaths()), { budget })
    expect(failed).toMatchObject({
      ok: false,
      error: { kind: 'steps', message: expect.stringMatching(/has about 2\^\d+ paths/) },
    })
    expect(failed.stats.steps).toBeLessThan(budget)
  })

  it('bound path listings before listing them', async () => {
    const engine = queryEngine(RICH_SBOM_SPEC, dependencyLayers(80))
    const relation = Q.paths('group', Q.nodes('dependencyGroup'), Q.nodes('package', 'id', 'x@1').listers('subject', 'dependency'))
    const budget = 1e6
    const failed = await engine.run(engine.compile(relation.all()), { budget })
    expect(failed).toMatchObject({
      ok: false,
      error: { kind: 'steps', message: expect.stringMatching(/need up to about 2\^\d+ steps/) },
    })
    expect(failed.stats.steps).toBeLessThan(budget)
    const shortest = await valueOf(engine, relation.shortest(3), 'shortest', { budget })
    expect(shortest.value.listings.map(listing => listing.paths.map(path => path[0]?.nodes.length))).toEqual([[81, 81, 81]])
  })

  it('bound each listed pair by its own paths', async () => {
    const targets = 20
    const doc = shortBesideLong(targets, 1000)
    const ids = Array.from({ length: targets }, (_, at) => Q.nodes('package', 'id', `t${at}@1`))
    const relation = Q.paths(
      'group',
      Q.nodes('dependencyGroup'),
      ids.reduce((all, id) => all.union(id)).listers('subject', 'dependency'),
    )
    const unbounded = queryEngine(RICH_SBOM_SPEC, doc)
    const { steps } = (await unbounded.run(unbounded.compile(relation.all()))).stats
    const engine = queryEngine(RICH_SBOM_SPEC, doc)
    const listed = await valueOf(engine, relation.all(), 'all', { budget: steps })
    expect(listed.value.listings.map(listing => listing.paths.map(path => path[0]?.nodes.length))).toEqual(
      Array.from({ length: targets }, () => [1]),
    )
  })

  it('answer a run within its limits while another run on the same build fails', async () => {
    const doc = memberLayers(12)
    const engine = queryEngine(RICH_SBOM_SPEC, doc)
    const plan = engine.compile(Q.chains('group', Q.nodes('package'), 10))
    const [small, large] = await Promise.all([engine.run(plan, { memoryLimit: 0 }), engine.run(plan)])
    expect(small).toMatchObject({ ok: false, error: { kind: 'memory' } })
    expect(large.ok).toBe(true)
    expect(answered(await engine.run(plan)).value).toEqual(answered(large).value)
  })

  it('charge what a run keeps to the run that builds it', async () => {
    const doc = memberLayers(12)
    const fresh = () => queryEngine(RICH_SBOM_SPEC, doc)
    const query = Q.chains('group', Q.nodes('package'), 10)
    const engine = fresh()
    const plan = engine.compile(query)
    const first = await engine.run(plan)
    expect(first.stats.held).toBeGreaterThan(0)
    expect((await engine.run(plan)).stats.held).toBe(0)

    const limited = fresh()
    const over = await limited.run(limited.compile(query), { memoryLimit: 0 })
    expect(over).toMatchObject({ ok: false, error: { kind: 'memory' } })
    const retried = await limited.run(limited.compile(query))
    expect(retried.stats.held).toBe(first.stats.held)
    expect(withoutUniverse(answered(retried).value)).toEqual(withoutUniverse(answered(first).value))
  })

  it('drop what a failed run kept', async () => {
    const doc = memberLayers(6)
    const query = Q.paths('group', Q.nodes('dependencyGroup'), Q.nodes('dependency'), 'all').count()
    const fresh = queryEngine(RICH_SBOM_SPEC, doc)
    const first = await fresh.run(fresh.compile(query))
    expect(first.stats.held).toBeGreaterThan(0)
    const engine = queryEngine(RICH_SBOM_SPEC, doc)
    const plan = engine.compile(query)
    expect(await engine.run(plan, { budget: first.stats.steps - 1 })).toMatchObject({
      ok: false,
      error: { kind: 'steps' },
    })
    const retried = await engine.run(plan)
    expect(retried.stats.held).toBe(first.stats.held)
    expect(answered(retried).value).toEqual(answered(first).value)
  })

  it('drop the subject caches a failed run kept', async () => {
    const doc = memberLayers(6)
    const uses = Q.subjects('group').under('use')
    const query = uses.except(Q.subjects('group', 'name', 'test').under('use')).ends()
    const fresh = queryEngine(RICH_SBOM_SPEC, doc)
    const first = await fresh.run(fresh.compile(query))
    expect(first.stats.held).toBeGreaterThan(0)
    const engine = queryEngine(RICH_SBOM_SPEC, doc)
    const plan = engine.compile(query)
    expect(await engine.run(plan, { budget: first.stats.steps - 1 })).toMatchObject({
      ok: false,
      error: { kind: 'steps' },
    })
    const retried = await engine.run(plan)
    expect(retried.stats.held).toBe(first.stats.held)
    expect(answered(retried).value).toEqual(answered(first).value)
  })

  it('charge a universe listed after its run to the work listing it', async () => {
    const doc = memberLayers(4)
    const engine = queryEngine(RICH_SBOM_SPEC, doc)
    const uses = Q.subjects('group').under('use')
    const plan = engine.compile(uses.except(Q.subjects('group', 'name', 'test').under('use')).ends().follow('subject'))
    const { value } = answered(await engine.run(plan))
    if (value.sort !== 'nodes' || !value.universe) {
      throw new Error('Expected an all-but answer')
    }
    const { nodes, steps, held } = await universeNodes(value.universe)
    expect(steps).toBeGreaterThan(0)
    expect(held).toBeGreaterThanOrEqual(8 * nodes.length)
    const again = await universeNodes(value.universe)
    expect(again.steps).toBeGreaterThanOrEqual(nodes.length)
    expect(again.held).toBe(0)
    expect(await value.universe.nodes({ budget: 0 })).toMatchObject({ ok: false, error: { kind: 'steps' } })
    expect(await value.universe.nodes({ memoryLimit: 0 })).toMatchObject({ ok: true })
  })

  it('charge the overlay index to the run that inverts it', async () => {
    const engine = await engineOf(atlas())
    const plan = engine.compile(Q.subjects('leg').where(Q.overlay('atlas.scenic').exists().on('route')))
    const first = await engine.run(plan)
    expect(first.stats.held).toBeGreaterThan(0)
    expect((await engine.run(plan)).stats.held).toBeLessThan(first.stats.held)
    const limited = await engineOf(atlas())
    const over = await limited.run(limited.compile(Q.subjects('route').where(Q.overlay('atlas.scenic').exists())), {
      memoryLimit: 0,
    })
    expect(over).toMatchObject({ ok: false, error: { kind: 'memory' } })
  })
})
