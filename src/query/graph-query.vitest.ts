import { describe, expect, it } from 'vitest'

import atlasJson from '../testing/test-atlas-spec.json' with { type: 'json' }
import { RICH_SBOM_HEADER, RICH_SBOM_SPEC } from '../format/document.js'
import { GraphAttribution } from './graph-query-attribution.js'
import { identityCounts } from './graph-query-counts.js'
import {
  GraphCrossings,
  GraphIntoPathsError,
  GraphIntoPathsIndex,
  GraphUnresolved,
  enteredFrom,
  intoAnswers,
} from './graph-query-members.js'
import {
  GraphQueryBudgetError,
  GraphQueryModel,
  GraphQueryWork,
  graphQueryRecords,
  listOf,
} from './graph-query-model.js'
import {
  condense,
  contextCone,
  countPaths,
  subgraph,
} from './graph-query-paths.js'
import {
  GraphShortestPaths,
  GraphShortestPathsError,
  compareShortest,
} from './graph-query-shortest.js'
import {
  GraphComplementError,
  GraphSubjectsError,
} from './graph-query-subjects.js'
import {
  GraphQueryEngine,
  GraphQueryError,
  Q,
  graphQueryFailureOf,
} from './graph-query.js'
import { compileGraphSpec } from '../graph/graph-spec.js'
import { GraphDocumentStore } from '../graph/graph-store.js'
import { GraphOverlays } from '../overlay/overlay.js'
import { defineGraphOverlayRegistry } from '../overlay/overlay-registry.js'
import { ATLAS_OVERLAY_SPECS } from '../testing/test-atlas-overlays.generated.js'
import { answered } from '../testing/test-utils.js'

import type { GraphCount } from './graph-query-counts.js'
import type {
  GraphQuerySort,
  GraphQueryValue,
  NodesExpr,
  QueryExpr,
} from './graph-query.js'
import type { GraphSetOperation } from './graph-query-subjects.js'
import type { GraphCrossingEntry, GraphSegment } from './graph-query-members.js'
import type { GraphSpec } from '../graph/graph-spec.js'

const ATLAS = compileGraphSpec(atlasJson)
const ATLAS_HEADER = { is: 'atlas-header', format: 'atlas', version: 1 }

function work(limit = 1e7): GraphQueryWork {
  return new GraphQueryWork('test', limit)
}

async function modelOf(
  spec: GraphSpec,
  walk: string,
  doc: readonly unknown[],
): Promise<GraphQueryModel> {
  return GraphQueryModel.load(spec, walk, graphQueryRecords(spec, doc), new GraphQueryWork('test', Infinity))
}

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

async function intoPaths(
  doc: readonly unknown[],
  subject: number,
  entry: GraphCrossingEntry = 'all',
): Promise<GraphIntoPathsIndex> {
  const model = await modelOf(RICH_SBOM_SPEC, 'group', doc)
  const budget = work()
  const crossings = await GraphCrossings.build(model, budget)
  return GraphIntoPathsIndex.build(
    model,
    crossings,
    model.naming([subject]),
    budget,
    entry,
  )
}

function counts(index: GraphIntoPathsIndex): [number, GraphCount][] {
  return [...index.answers.values()]
    .map(({ into, count }): [number, GraphCount] => [into, count])
    .sort(([a], [b]) => a - b)
}

async function listed(
  index: GraphIntoPathsIndex,
  into: number,
  budget = 1e7,
): Promise<GraphSegment[][]> {
  const found: GraphSegment[][] = []
  for await (const path of index.paths(into, work(budget))) {
    found.push(path)
  }
  return found
}

// Two members per layer, each bringing in both of the layer below; the
// bottom two depend on x.
function memberLayers(layers: number): unknown[] {
  const doc: unknown[] = [
    RICH_SBOM_HEADER,
    { type: 'package', id: 'x@1' },
    { type: 'dependency', package: 1 },
  ]
  const firstModule = doc.length
  const members = 2 * layers
  const firstGroup = firstModule + members
  const firstMember = firstGroup + members
  for (let at = 0; at < members; at++) {
    doc.push({ type: 'dependency', member: firstMember + at })
  }
  for (let at = 0; at < members; at++) {
    const layer = Math.floor(at / 2)
    const below = layer
      ? [firstModule + 2 * (layer - 1), firstModule + 2 * (layer - 1) + 1]
      : [2]
    doc.push({ type: 'dependencyGroup', name: `g${at}`, direct: below })
  }
  for (let at = 0; at < members; at++) {
    doc.push({
      type: 'member',
      key: `m${String(at).padStart(4, '0')}`,
      dependencyGroups: [firstGroup + at],
    })
  }
  const all = Array.from({ length: members }, (_, at) => firstMember + at)
  const workspace =
    doc.push({ type: 'workspace', root: all[0], members: all }) - 1
  doc.push({ type: 'producer', tool: 't', workspaces: [workspace] })
  return doc
}

describe('paths per crossing target', () => {
  it('counts each member’s paths through the members it brings in, into all their groups', async () => {
    expect(counts(await intoPaths(MODULES, 1))).toEqual([
      [13, 5],
      [14, 2],
      [15, 3],
      [16, 2],
    ])
  })

  it('enters only the group of the same name under the other entry rule', async () => {
    expect(counts(await intoPaths(MODULES, 1, 'matching'))).toEqual([
      [13, 3],
      [14, 1],
      [15, 2],
      [16, 2],
    ])
  })

  it('lists every path once, as segments per member', async () => {
    const found = await listed(await intoPaths(MODULES, 1), 13)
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
    const index = await intoPaths(memberLayers(80), 1)
    const top = Math.max(...index.answers.keys())
    expect(index.answers.get(top)?.count).toBe(2n ** 79n)
    await expect(listed(index, top, 1e6)).rejects.toThrow(GraphIntoPathsError)
    await expect(listed(index, top, 1e6)).rejects.toMatchObject({
      count: 2n ** 79n,
    })
  })

  it('lists paths across members in time linear in their size', async () => {
    const index = await intoPaths(memberLayers(8), 1)
    const top = Math.max(...index.answers.keys())
    const found = await listed(index, top, 20_000)
    expect(found).toHaveLength(2 ** 7)
    expect(found.every(path => path.length === 8)).toBe(true)
  })
})

// Members that bring each other in, cycles included, with replacements.
function memberKeys(doc: readonly unknown[]): string[] {
  return doc.flatMap(record =>
    typeof record === 'object' && record !== null && 'type' in record && record.type === 'member' &&
    'key' in record && typeof record.key === 'string'
      ? [record.key]
      : [],
  )
}

function randomModules(seed: number): unknown[] {
  let state = seed
  const random = (below: number) => {
    state = (state + 0x6d2b79f5) | 0
    let mixed = Math.imul(state ^ (state >>> 15), 1 | state)
    mixed ^= mixed + Math.imul(mixed ^ (mixed >>> 7), 61 | mixed)
    return ((mixed ^ (mixed >>> 14)) >>> 0) % below
  }
  const pick = (from: number, count: number, most: number) => {
    const found = new Set<number>()
    for (let left = random(most + 1); left > 0; left--) {
      found.add(from + random(count))
    }
    return [...found].sort((a, b) => a - b)
  }
  const doc: unknown[] = [RICH_SBOM_HEADER]
  const packages = 3
  for (let at = 0; at < packages; at++) {
    doc.push({ type: 'package', id: `p${at}@1` })
  }
  const members = 2 + random(4)
  const deps = 6 + random(10)
  const firstDep = doc.length
  const firstReplacement = firstDep + deps
  const replacements = random(3)
  const firstGroup = firstReplacement + replacements
  const groups = members + random(members)
  const firstMember = firstGroup + groups
  for (let at = 0; at < deps; at++) {
    const dependsOn = pick(firstDep, deps, 2).filter(next => next !== firstDep + at)
    const rest = dependsOn.length ? { dependsOn } : {}
    doc.push(
      random(3) === 0
        ? { type: 'dependency', member: firstMember + random(members), ...rest }
        : { type: 'dependency', package: 1 + random(packages), ...rest },
    )
  }
  for (let at = 0; at < replacements; at++) {
    const from = firstDep + random(deps)
    doc.push({ type: 'replacement', from, to: firstDep + ((from - firstDep + 1 + random(deps - 1)) % deps) })
  }
  for (let at = 0; at < groups; at++) {
    const direct = pick(firstDep, deps, 3)
    const replaced = pick(firstReplacement, replacements, replacements)
    doc.push({
      type: 'dependencyGroup',
      name: random(2) ? 'main' : 'test',
      ...(direct.length ? { direct } : {}),
      ...(replaced.length ? { replacements: replaced } : {}),
    })
  }
  for (let at = 0; at < members; at++) {
    doc.push({
      type: 'member',
      key: `m${at}`,
      dependencyGroups: [firstGroup + (at % groups), ...pick(firstGroup, groups, 1)].filter(
        (group, index, all) => all.indexOf(group) === index,
      ).sort((a, b) => a - b),
    })
  }
  const all = Array.from({ length: members }, (_, at) => firstMember + at)
  const workspace = doc.push({ type: 'workspace', root: all[0], members: all }) - 1
  doc.push({ type: 'producer', tool: 't', workspaces: [workspace] })
  return doc
}

// Each walk source's own copy of its walk, every crossing an end.
async function referenceCounts(
  model: GraphQueryModel,
  targets: readonly number[],
  entry: GraphCrossingEntry,
): Promise<Map<number, bigint>> {
  const budget = work()
  const sinks = new Set(targets)
  const crossingNodes: number[] = []
  for (let node = 0; node < model.size; node++) {
    if (model.crossing[node]) {
      crossingNodes.push(node)
    }
  }
  const sources = model.positionsOf(model.walk.from)
  const { size } = model
  const id = (source: number, node: number) => source * size + node
  const edges = new Map<number, number[]>()
  const nodes: number[] = []
  const rootsOf = new Map<number, number[]>()
  const links: [number, number][] = []
  for (const source of sources) {
    const context = model.contextOf(source)
    const to = context?.to ?? new Map<number, number>()
    const cone = contextCone(model, context, [...targets, ...crossingNodes], budget)
    const roots = Array.from(listOf(model.roots, source)).filter(root => cone.has(root))
    rootsOf.set(source, roots.map(root => id(source, root)))
    const seen = new Set(roots)
    const pending = [...roots]
    for (let node = pending.pop(); node !== undefined; node = pending.pop()) {
      nodes.push(id(source, node))
      const out: number[] = []
      edges.set(id(source, node), out)
      if (sinks.has(node)) {
        continue
      }
      for (const child of listOf(model.step, node)) {
        const next = to.get(child) ?? child
        if (cone.has(next)) {
          out.push(id(source, next))
          if (!seen.has(next)) {
            seen.add(next)
            pending.push(next)
          }
        }
      }
      if (model.crossing[node]) {
        for (const other of enteredFrom(model, model.subjectOf[node] ?? -1, source, entry)) {
          links.push([id(source, node), other])
        }
      }
    }
  }
  for (const [from, other] of links) {
    edges.get(from)?.push(...(rootsOf.get(other) ?? []))
  }
  const graph = {
    source: -1,
    roots: [],
    nodes,
    targets: nodes.filter(node => sinks.has(node % size)),
    edges,
  }
  const condensed = await condense(graph, budget, [...rootsOf.values()].flat())
  const found = new Map<number, bigint>()
  for (const into of model.positionsOf(model.walk.cross?.into ?? -1)) {
    let count = 0n
    for (const source of listOf(model.enter, into)) {
      for (const root of rootsOf.get(source) ?? []) {
        count += BigInt(condensed.counts.get(condensed.componentOf.get(root) ?? -1) ?? 0)
      }
    }
    if (count) {
      found.set(into, count)
    }
  }
  return found
}

describe('paths per crossing target, against each walk source’s own copy', () => {
  it.each(Array.from({ length: 150 }, (_, seed) => seed + 1))(
    'counts and lists alike, seed %i',
    async seed => {
      const doc = randomModules(seed)
      const model = await modelOf(RICH_SBOM_SPEC, 'group', doc)
      const crossings = await GraphCrossings.build(model, work())
      for (const entry of ['all', 'matching'] as const) {
        for (const pkg of [1, 2, 3]) {
          const targets = model.naming([pkg])
          const index = await GraphIntoPathsIndex.build(model, crossings, targets, work(), entry)
          const expected = await referenceCounts(model, targets, entry)
          expect(
            new Map([...index.answers].map(([into, { count }]) => [into, BigInt(count)])),
          ).toEqual(expected)
          for (const [into, count] of expected) {
            if (count > 200n) {
              continue
            }
            const found = await listed(index, into)
            expect(BigInt(found.length)).toBe(count)
            for (const path of found) {
              const [first] = path
              expect(first?.into).toBe(into)
              expect(Array.from(listOf(model.enter, into))).toContain(first?.source)
              const last = path[path.length - 1]?.nodes
              expect(targets).toContain(last?.[last.length - 1])
            }
          }
        }
      }
    },
  )
})

describe('the shortest paths per target, against the full listing', () => {
  it.each(Array.from({ length: 150 }, (_, seed) => seed + 1))(
    'lists the first k in canonical order, seed %i',
    async seed => {
      const doc = randomModules(seed)
      const model = await modelOf(RICH_SBOM_SPEC, 'group', doc)
      const crossings = await GraphCrossings.build(model, work())
      for (const entry of ['all', 'matching'] as const) {
        for (const pkg of [1, 2, 3]) {
          const targets = model.naming([pkg])
          const index = await GraphIntoPathsIndex.build(model, crossings, targets, work(), entry)
          const shortest = await GraphShortestPaths.build(model, crossings, targets, work(), entry, {
            total: true,
          })
          expect(shortest.intos()).toEqual([...index.answers.keys()].sort((a, b) => a - b))
          for (const [into, { count }] of index.answers) {
            expect(shortest.total(into)).toBe(BigInt(count))
            if (BigInt(count) > 200n) {
              continue
            }
            const all = (await listed(index, into)).sort(compareShortest)
            for (const k of [1, 3, 10]) {
              const found: GraphSegment[][] = []
              const spent = work()
              for await (const path of shortest.paths([into], k, spent)) {
                found.push(path)
              }
              expect(found).toEqual(all.slice(0, k))
              expect(BigInt(spent.spent)).toBeLessThanOrEqual(shortest.bound([into], k))
            }
          }
          const intos = shortest.intos()
          if (intos.every(into => BigInt(index.answers.get(into)?.count ?? 0) <= 200n)) {
            const all: GraphSegment[][] = []
            for (const into of intos) {
              all.push(...(await listed(index, into)))
            }
            const found: GraphSegment[][] = []
            for await (const path of shortest.paths(intos, 10, work())) {
              found.push(path)
            }
            expect(found).toEqual(all.sort(compareShortest).slice(0, 10))
          }
        }
      }
    },
  )
})

// Region north has routes main and alt from A through B, alt detouring at
// B to C, past which nothing is mapped. Region south's route transfers into
// north, then reaches D.
function atlas(): unknown[] {
  return [
    ATLAS_HEADER,
    { is: 'place', code: 'A' },
    { is: 'place', code: 'B' },
    { is: 'place', code: 'C' },
    { is: 'place', code: 'D' },
    { is: 'stop', place: 3, unmapped: true },
    { is: 'stop', place: 4 },
    { is: 'stop', place: 2, next: [6] },
    { is: 'stop', place: 1, next: [7] },
    { is: 'stop', region: 14, next: [6] },
    { is: 'detour', skip: 7, take: 5 },
    { is: 'route', label: 'main', starts: [8] },
    { is: 'route', label: 'alt', starts: [8], detours: [10] },
    { is: 'route', label: 'main', starts: [9] },
    { is: 'region', name: 'north', routes: [11, 12] },
    { is: 'region', name: 'south', routes: [13] },
    { is: 'map', title: 't', regions: [14, 15] },
  ]
}

describe('queries over a spec of another format', () => {
  it('counts each route’s paths under its detours', async () => {
    const model = await modelOf(ATLAS, 'route', atlas())
    const toD = await identityCounts(model, model.naming([4]), work())
    const byRoute = (route: number) => toD.count(model.identityOf[route] ?? -1)
    expect([byRoute(11), byRoute(12), byRoute(13)]).toEqual([1, 0, 1])
    const toC = await identityCounts(model, model.naming([3]), work())
    expect(toC.count(model.identityOf[12] ?? -1)).toBe(1)
    expect(toC.count(model.identityOf[11] ?? -1)).toBe(0)
  })

  it('answers per region, through transfers, with the unmapped stops passed', async () => {
    const model = await modelOf(ATLAS, 'route', atlas())
    const budget = work()
    const crossings = await GraphCrossings.build(model, budget)
    const unresolved = await GraphUnresolved.load(model, budget)
    const answers = await intoAnswers(
      model,
      crossings,
      unresolved,
      model.naming([4]),
      budget,
      'all',
    )
    expect(
      answers.map(({ into, reaches, unresolved }) => [
        into,
        reaches,
        [...unresolved],
      ]),
    ).toEqual([
      [14, true, [5]],
      [15, true, [5]],
    ])
    const matching = await intoAnswers(
      model,
      crossings,
      unresolved,
      model.naming([3]),
      budget,
      'matching',
    )
    expect(matching.map(({ reaches }) => reaches)).toEqual([true, false])
  })

  it('takes the nodes a host marks unresolved as well', async () => {
    const model = await modelOf(ATLAS, 'route', atlas())
    const unresolved = await GraphUnresolved.load(model, work(), [6])
    expect([...unresolved.nodes]).toEqual([5, 6])
  })

  it('attributes many subjects at once, through transfers', async () => {
    const model = await modelOf(ATLAS, 'route', atlas())
    const budget = work()
    const crossings = await GraphCrossings.build(model, budget)
    const attribution = await GraphAttribution.build(model, [3, 4], budget)
    expect([...attribution.reachersOf(4).sources]).toEqual([11, 13])
    expect([...attribution.reachersOf(3).sources]).toEqual([12])
    expect([...attribution.intosOf(3, crossings, budget)]).toEqual([14, 15])
  })

  it('fails loudly past its budget', async () => {
    const model = await modelOf(ATLAS, 'route', atlas())
    await expect(
      identityCounts(model, model.naming([4]), work(3)),
    ).rejects.toThrow(GraphQueryBudgetError)
  })
})

// Random walks with cycles and detours: the shadow delta counts what a
// sub-graph per walk source counts.
function randomAtlas(seed: number): unknown[] {
  let state = seed
  const random = (below: number) => {
    state = (state + 0x6d2b79f5) | 0
    let mixed = Math.imul(state ^ (state >>> 15), 1 | state)
    mixed ^= mixed + Math.imul(mixed ^ (mixed >>> 7), 61 | mixed)
    return ((mixed ^ (mixed >>> 14)) >>> 0) % below
  }
  const doc: unknown[] = [ATLAS_HEADER]
  const places = 4
  for (let at = 0; at < places; at++) {
    doc.push({ is: 'place', code: `p${at}` })
  }
  const firstStop = doc.length
  const stops = 12 + random(12)
  for (let at = 0; at < stops; at++) {
    const next = new Set<number>()
    for (let edge = random(4); edge > 0; edge--) {
      next.add(firstStop + random(stops))
    }
    doc.push({
      is: 'stop',
      place: 1 + random(places),
      next: [...next].sort((a, b) => a - b),
    })
  }
  const firstDetour = doc.length
  for (let at = 0; at < 4; at++) {
    doc.push({
      is: 'detour',
      skip: firstStop + 2 * at,
      take: firstStop + 2 * at + 1 + random(stops - 2 * at - 1),
    })
  }
  const firstRoute = doc.length
  const routes = 6
  for (let at = 0; at < routes; at++) {
    const detours = new Set<number>()
    for (let pick = random(3); pick > 0; pick--) {
      detours.add(firstDetour + random(4))
    }
    doc.push({
      is: 'route',
      label: `r${at}`,
      starts: [firstStop + random(stops)],
      detours: [...detours].sort((a, b) => a - b),
    })
  }
  const region = doc.push({
    is: 'region',
    name: 'all',
    routes: Array.from({ length: routes }, (_, at) => firstRoute + at),
  })
  doc.push({ is: 'map', title: 't', regions: [region - 1] })
  return doc
}

describe('counting by shadow delta', () => {
  it.each(Array.from({ length: 40 }, (_, seed) => seed + 1))(
    'counts what each walk source’s sub-graph counts, seed %i',
    async seed => {
      const model = await modelOf(ATLAS, 'route', randomAtlas(seed))
      for (const place of [1, 2, 3, 4]) {
        const targets = model.naming([place])
        const delta = await identityCounts(model, targets, work())
        for (const route of model.positionsOf(
          ATLAS.kindIndex.get('route') ?? -1,
        )) {
          const graph = subgraph(model, route, targets, work())
          const { count } = await countPaths(graph, work())
          expect(BigInt(delta.count(model.identityOf[route] ?? -1))).toBe(
            BigInt(count),
          )
        }
      }
    },
  )
})

const ATLAS_OVERLAYS = defineGraphOverlayRegistry(ATLAS_OVERLAY_SPECS)

async function engineOf(
  doc: readonly unknown[],
  closed: readonly number[] = [],
): Promise<GraphQueryEngine> {
  const overlays = new GraphOverlays(
    await GraphDocumentStore.read(ATLAS, doc),
    ATLAS_OVERLAYS,
  )
  overlays.set('atlas.scenic', [16, 14, 12], true)
  for (const place of closed) {
    overlays.set('atlas.closed', [place], true)
  }
  const written = await overlays.document()
  return new GraphQueryEngine(ATLAS, graphQueryRecords(ATLAS, written), {
    overlays: await GraphOverlays.read(
      await GraphDocumentStore.read(ATLAS, written),
      written,
      ATLAS_OVERLAYS,
    ),
    unresolvedOverlays: ['atlas.closed'],
  })
}

async function answer(
  engine: GraphQueryEngine,
  query: QueryExpr<GraphQuerySort>,
): Promise<{ value: GraphQueryValue; caveat: readonly number[] }> {
  return answered(await engine.run(engine.compile(query)))
}

async function pathsIn(
  engine: GraphQueryEngine,
  value: GraphQueryValue,
): Promise<number[][]> {
  if (value.sort !== 'subjects') {
    throw new Error(`Expected subjects, not ${value.sort}`)
  }
  const found: number[][] = []
  for await (const path of value.set.paths(engine.space)) {
    found.push(path)
  }
  return found.sort((x, y) => x.join().localeCompare(y.join()))
}

const AT_D = Q.nodes('place', 'code', 'D').listers('at', 'stop')

describe('the query language over a spec of another format', () => {
  it('finds subjects by their anchor’s identity', async () => {
    const engine = await engineOf(atlas())
    const { value } = await answer(engine, Q.subjects('route', 'label', 'main'))
    expect(await pathsIn(engine, value)).toEqual([
      [16, 14, 11],
      [16, 15, 13],
    ])
  })

  it('finds where walks reach nodes, through transfers', async () => {
    const engine = await engineOf(atlas())
    const reaching = Q.occurrences('leg', AT_D).reaching()
    const { value, caveat } = await answer(engine, reaching)
    expect(await pathsIn(engine, value)).toEqual([
      [16, 14, 11, 6],
      [16, 15, 13, 6],
      [16, 15, 13, 9],
    ])
    expect(caveat).toEqual([5])
    const regions = await answer(engine, reaching.up('region'))
    expect(await pathsIn(engine, regions.value)).toEqual([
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
    expect(await pathsIn(engine, legs.value)).toEqual([
      [16, 14, 12, 5],
      [16, 14, 12, 8],
    ])
    const others = await answer(engine, Q.subjects('leg').where(scenic.not()))
    expect(others.value.sort === 'subjects' && others.value.set.complemented)
      .toBe(true)
    expect((await pathsIn(engine, others.value)).length).toBe(5)
    const places = await answer(
      engine,
      Q.subjects('leg').where(scenic).ends().follow('at', 'place'),
    )
    expect(places.value).toMatchObject({ sort: 'nodes', nodes: [1, 3] })
  })

  it('names the nodes only some subjects end in, from all but them', async () => {
    const engine = await engineOf(atlas())
    const alt = Q.subjects('route', 'label', 'alt').under('leg')
    const onlyAlt = Q.subjects('leg').except(alt).ends().follow('at', 'place')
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
      Q.subjects('leg').except(alt).ends().follow('at', 'place'),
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
    const model = await engine.model('route', new GraphQueryWork('test', Infinity))
    const index = await GraphIntoPathsIndex.build(
      model,
      await GraphCrossings.build(model, work()),
      model.naming([4]),
      work(),
      'all',
    )
    const perInto = (await answer(engine, Q.chains('route', D, 1, { total: true }))).value
    const expected = await Promise.all(
      [...index.answers.keys()].sort((a, b) => a - b).map(async into => ({
        target: 4,
        into,
        paths: (await listed(index, into)).sort(compareShortest).slice(0, 1),
        total: BigInt(index.answers.get(into)?.count ?? 0),
      })),
    )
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
    expect(await pathsIn(engine, (await answer(engine, query)).value)).toEqual([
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
    expect(() => engine.compile(graphs.paths(limit))).toThrow('paths takes a positive whole limit')
  })
})

function withoutUniverse(value: GraphQueryValue): GraphQueryValue {
  if (value.sort !== 'nodes') {
    return value
  }
  const { universe: _, ...rest } = value
  return rest
}

describe('universes of all-but answers, held without listing them', () => {
  const uses = Q.subjects('group').under('use')
  const tests = Q.subjects('group', 'name', 'test').under('use')
  const ends = uses.except(tests).ends()
  const packages = (set: typeof uses) => set.ends().follow('subject', 'package')
  const queries = {
    ends,
    follow: ends.follow('subject', 'package'),
    listers: ends.listers('dependsOn', 'dependency'),
    onlyTest: packages(tests).except(packages(uses.except(tests))),
    neverTest: packages(uses.except(tests)).except(packages(tests)),
  }

  it.each(Array.from({ length: 100 }, (_, seed) => seed + 1))(
    'hold what they list and answer as listed, seed %i',
    async seed => {
      const doc = randomModules(seed)
      const fresh = () =>
        new GraphQueryEngine(RICH_SBOM_SPEC, graphQueryRecords(RICH_SBOM_SPEC, doc))
      for (const query of Object.values(queries)) {
        const held = fresh()
        const plan = held.compile(query)
        const probed = answered(await held.run(plan))
        const listed = fresh()
        const first = answered(await listed.run(plan))
        if (first.value.sort === 'nodes' && first.value.universe) {
          const { universe } = first.value
          const all = Array.from({ length: listed.space.graph.size }, (_, node) => node)
          expect(await listed.holding(universe, all, new GraphQueryWork('test', Infinity))).toEqual(new Set(await universe.list(new GraphQueryWork('test', Infinity))))
          await listed.universeNodes(universe, new GraphQueryWork('test', Infinity))
        }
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
        const engine = new GraphQueryEngine(RICH_SBOM_SPEC, graphQueryRecords(RICH_SBOM_SPEC, doc))
        const answer = async (query: NodesExpr) => {
          const { value } = answered(await engine.run(engine.compile(query)))
          if (value.sort !== 'nodes') {
            throw new Error(`Not nodes: ${value.sort}`)
          }
          return value
        }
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
          expect(await allBut.universe?.list(new GraphQueryWork('test', Infinity))).toEqual(every)
        }
      }
    },
  )

  const operations: readonly GraphSetOperation[] = ['union', 'intersect', 'except']

  it.each(Array.from({ length: 30 }, (_, seed) => seed + 1))(
    'combine all-but answers of different universes as their lists, seed %i',
    async seed => {
      const doc = randomModules(seed)
      const engine = new GraphQueryEngine(RICH_SBOM_SPEC, graphQueryRecords(RICH_SBOM_SPEC, doc))
      const listed = async (query: NodesExpr): Promise<number[]> => {
        const { value } = answered(await engine.run(engine.compile(query)))
        if (value.sort !== 'nodes') {
          throw new Error(`Not nodes: ${value.sort}`)
        }
        if (!value.complemented) {
          return [...value.nodes]
        }
        const out = new Set(value.nodes)
        return [...((await value.universe?.list(new GraphQueryWork('test', Infinity))) ?? [])].filter(
          node => !out.has(node),
        )
      }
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
    const result = await engine.run(engine.compile(Q.subjects('leg').ends().follow('at', 'place')))
    expect(result.ok).toBe(true)
    expect(result.stats.steps).toBeGreaterThan(0)
    expect(result.stats.ms).toBeGreaterThanOrEqual(0)
  })

  it('fail with a result for what the query or the data rule out', async () => {
    const engine = await engineOf(atlas())
    const unbound = await engine.run(engine.compile(Q.nodes('place', 'code', Q.param('code'))))
    expect(unbound).toMatchObject({ ok: false, error: { kind: 'query', message: 'No value for $code' } })
  })

  it.each([
    [new GraphQueryBudgetError('q', 5), 'steps'],
    [new GraphQueryBudgetError('q', 5, 'time'), 'time'],
    [new GraphQueryBudgetError('q', 5, 'memory'), 'memory'],
    [new GraphShortestPathsError(10n, 5), 'steps'],
    [new GraphComplementError('no'), 'unanswerable'],
    [new GraphSubjectsError('no'), 'unanswerable'],
    [new GraphQueryError('spec', 'no'), 'query'],
  ])('report %s as a %s failure', (error, kind) => {
    expect(graphQueryFailureOf(error)).toMatchObject({ kind })
  })

  it('rethrow what is not a failure of the run', () => {
    expect(graphQueryFailureOf(new TypeError('a bug'))).toBeUndefined()
  })

  it('fail once the clock passes the time limit', async () => {
    const work = new GraphQueryWork('test', Infinity, 0)
    const after = performance.now() + 1
    while (performance.now() < after) {
      continue
    }
    expect(() => work.step(4095)).not.toThrow()
    expect(() => work.step()).toThrow(GraphQueryBudgetError)
    const doc = memberLayers(12)
    const engine = new GraphQueryEngine(RICH_SBOM_SPEC, graphQueryRecords(RICH_SBOM_SPEC, doc))
    const plan = engine.compile(Q.chains('group', Q.nodes('package'), 10))
    const timed = await engine.run(plan, { timeLimitMs: 0 })
    expect(timed).toMatchObject({ ok: false, error: { kind: 'time' } })
    expect(answered(await engine.run(plan)).value.sort).toBe('chains')
    expect(answered(await engine.run(plan, { budget: Infinity, timeLimitMs: 60_000 })).value.sort).toBe('chains')
    expect(answered(await engine.run(plan, { budget: 1e6 + 0.5 })).value.sort).toBe('chains')
  })

  it('answer a run within its limits while another run on the same build fails', async () => {
    const doc = memberLayers(12)
    const engine = new GraphQueryEngine(RICH_SBOM_SPEC, graphQueryRecords(RICH_SBOM_SPEC, doc))
    const plan = engine.compile(Q.chains('group', Q.nodes('package'), 10))
    const [small, large] = await Promise.all([engine.run(plan, { memoryLimit: 0 }), engine.run(plan)])
    expect(small).toMatchObject({ ok: false, error: { kind: 'memory' } })
    expect(large.ok).toBe(true)
    expect(answered(await engine.run(plan)).value).toEqual(answered(large).value)
  })

  it('charge what a run keeps to the run that builds it', async () => {
    const doc = memberLayers(12)
    const fresh = () => new GraphQueryEngine(RICH_SBOM_SPEC, graphQueryRecords(RICH_SBOM_SPEC, doc))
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

  it('stop a model load on the limits of the run loading it', async () => {
    const records = graphQueryRecords(RICH_SBOM_SPEC, memberLayers(12))
    const load = (work: GraphQueryWork) => GraphQueryModel.load(RICH_SBOM_SPEC, 'group', records, work)
    const full = new GraphQueryWork('test', Infinity)
    const model = await load(full)
    expect(full.held).toBe(model.held)
    const linear = model.size + model.step.targets.length
    await expect(load(new GraphQueryWork('test', linear))).rejects.toMatchObject({ budget: 'steps' })
    await expect(load(new GraphQueryWork('test', Infinity, Infinity, model.held - 1))).rejects.toMatchObject({
      budget: 'memory',
    })
    await load(new GraphQueryWork('test', Infinity, Infinity, model.held))
    const timed = new GraphQueryWork('test', Infinity, 0)
    const after = performance.now() + 1
    while (performance.now() < after) {
      continue
    }
    const large = graphQueryRecords(RICH_SBOM_SPEC, memberLayers(2000))
    await expect(GraphQueryModel.load(RICH_SBOM_SPEC, 'group', large, timed)).rejects.toMatchObject({
      budget: 'time',
    })
  })

  it('count an array the model shares once', async () => {
    const engine = new GraphQueryEngine(RICH_SBOM_SPEC, graphQueryRecords(RICH_SBOM_SPEC, memberLayers(4)))
    const model = await engine.model('unreached', new GraphQueryWork('test', Infinity))
    expect(model.cut).toBe(model.full)
    const shared = model.held
    const { of, members } = model.full
    model.cut = { of: Int32Array.from(of), members: { start: Int32Array.from(members.start), targets: Int32Array.from(members.targets) } }
    expect(model.held - shared).toBe(of.length + members.start.length + members.targets.length)
  })

  it('charge a universe listed after its run to the work listing it', async () => {
    const doc = memberLayers(4)
    const engine = new GraphQueryEngine(RICH_SBOM_SPEC, graphQueryRecords(RICH_SBOM_SPEC, doc))
    const uses = Q.subjects('group').under('use')
    const plan = engine.compile(uses.except(Q.subjects('group', 'name', 'test').under('use')).ends().follow('subject', 'package'))
    const { value } = answered(await engine.run(plan))
    if (value.sort !== 'nodes' || !value.universe) {
      throw new Error('Expected an all-but answer')
    }
    const work = new GraphQueryWork('host', Infinity)
    const { nodes } = await engine.universeNodes(value.universe, work)
    expect(work.spent).toBeGreaterThan(0)
    expect(work.held).toBeGreaterThanOrEqual(2 * nodes.length)
  })

  it('charge the overlay index to the run that inverts it', async () => {
    const engine = await engineOf(atlas())
    const plan = engine.compile(Q.subjects('leg').where(Q.overlay('atlas.scenic').exists().on('route')))
    const first = await engine.run(plan)
    expect(first.stats.held).toBeGreaterThan(0)
    expect((await engine.run(plan)).stats.held).toBe(0)
    const limited = await engineOf(atlas())
    const over = await limited.run(limited.compile(Q.subjects('route').where(Q.overlay('atlas.scenic').exists())), {
      memoryLimit: 0,
    })
    expect(over).toMatchObject({ ok: false, error: { kind: 'memory' } })
  })
})
