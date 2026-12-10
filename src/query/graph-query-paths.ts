import { addCounts } from './graph-query-counts.js'
import { listOf } from './graph-query-model.js'
import { forEachStronglyConnected } from '../util/sharing.js'

import type { GraphCount } from './graph-query-counts.js'
import type {
  GraphContext,
  GraphQueryModel,
  GraphQueryWork,
} from './graph-query-model.js'

/**
 * The part of one walk source's walk on a path from its roots to a target:
 * edges as its context reads them, and a path ends at the first target it
 * meets.
 */
export type GraphSubgraph = {
  readonly source: number
  readonly roots: readonly number[]
  readonly nodes: readonly number[]
  readonly targets: readonly number[]
  readonly edges: ReadonlyMap<number, readonly number[]>
}

export type GraphPathCount = {
  readonly count: GraphCount
  readonly longest: number
}

// Decimal formatting is superlinear in the digits; huge counts are shown by
// bit length.
export function sized(count: GraphCount): string {
  const big = BigInt(count)
  return big < 2n ** 64n ? String(big) : `about 2^${big.toString(2).length - 1}`
}

/** Listing every path could cost more than the budget left; `count` is exact. */
export class GraphPathsError extends Error {
  constructor(
    readonly from: number,
    readonly count: GraphCount,
    readonly bound: bigint,
    readonly budget: number,
  ) {
    super(
      `Record ${from} has ${sized(count)} paths, which need up to ${sized(bound)} steps; ${budget} are left`,
    )
  }
}

export function listingBound(count: GraphCount, longest: number): bigint {
  return BigInt(count) * BigInt(2 * longest + 1)
}

/** Sub-graphs of one query share the cone of each context. */
export type GraphConeCache = Map<GraphContext | undefined, ReadonlySet<number>>

/** The nodes that reach a target under the context. */
export function contextCone(
  model: GraphQueryModel,
  context: GraphContext | undefined,
  targets: readonly number[],
  work: GraphQueryWork,
): Set<number> {
  const to = context?.to ?? new Map<number, number>()
  const from = context?.from ?? new Map<number, number>()
  const cone = new Set(targets)
  const pending = [...targets]
  const reach = (node: number) => {
    if (!cone.has(node)) {
      cone.add(node)
      pending.push(node)
    }
  }
  for (let node = pending.pop(); node !== undefined; node = pending.pop()) {
    if (!to.has(node)) {
      const parents = listOf(model.reverseStep, node)
      work.step(parents.length + 1)
      parents.forEach(reach)
    }
    const source = from.get(node)
    if (source !== undefined) {
      const parents = listOf(model.reverseStep, source)
      work.step(parents.length)
      parents.forEach(reach)
    }
  }
  return cone
}

/** Whether a node reaches an end under one context. */
export type GraphCone = { has(node: number): boolean }

/** The nodes that reach an end, unrewritten. */
export function unrewrittenCone(
  model: GraphQueryModel,
  ends: Iterable<number>,
  work: GraphQueryWork,
): Uint8Array {
  const { start, targets } = model.reverseStep
  const plain = new Uint8Array(model.size)
  const pending: number[] = []
  for (const end of ends) {
    if (!plain[end]) {
      plain[end] = 1
      pending.push(end)
    }
  }
  for (let node = pending.pop(); node !== undefined; node = pending.pop()) {
    const last = start[node + 1] ?? 0
    const first = start[node] ?? 0
    work.step(last - first + 1)
    for (let edge = first; edge < last; edge++) {
      const parent = targets[edge] ?? 0
      if (!plain[parent]) {
        plain[parent] = 1
        pending.push(parent)
      }
    }
  }
  return plain
}

function sortedHas(sorted: Int32Array, value: number): boolean {
  let low = 0
  let high = sorted.length
  while (low < high) {
    const middle = (low + high) >>> 1
    if ((sorted[middle] ?? 0) < value) {
      low = middle + 1
    } else {
      high = middle
    }
  }
  return sorted[low] === value
}

/**
 * The cone under a context as walks from `roots` meet it, stopping at
 * `stops`: outside the context's shadow it is the unrewritten cone, and
 * inside only the nodes the walks reach are read again.
 */
export function walkCone(
  model: GraphQueryModel,
  plain: Uint8Array,
  ends: ReadonlySet<number>,
  context: number,
  roots: Iterable<number>,
  stops: ReadonlySet<number>,
  work: GraphQueryWork,
): GraphCone {
  const to = model.contexts[context]?.to
  if (!to?.size) {
    return { has: node => plain[node] === 1 }
  }
  const shadow = model.shadow(context, work)
  const inShadow = (node: number) => sortedHas(shadow, node)
  const seen = new Set<number>()
  const parents = new Map<number, number[]>()
  const cone = new Set<number>()
  const pending: number[] = []
  const meet = (node: number) => {
    if (!seen.has(node)) {
      seen.add(node)
      pending.push(node)
    }
  }
  for (const root of roots) {
    if (inShadow(root)) {
      meet(root)
    }
  }
  const { start, targets } = model.step
  const marked: number[] = []
  const mark = (node: number) => {
    if (!cone.has(node)) {
      cone.add(node)
      marked.push(node)
    }
  }
  for (let node = pending.pop(); node !== undefined; node = pending.pop()) {
    if (ends.has(node)) {
      mark(node)
    }
    if (stops.has(node)) {
      continue
    }
    const last = start[node + 1] ?? 0
    const first = start[node] ?? 0
    work.step(last - first)
    for (let edge = first; edge < last; edge++) {
      const child = targets[edge] ?? 0
      const read = to.get(child) ?? child
      if (inShadow(read)) {
        const known = parents.get(read)
        if (known) {
          known.push(node)
        } else {
          parents.set(read, [node])
        }
        meet(read)
      } else if (plain[read]) {
        mark(node)
      }
    }
  }
  for (let node = marked.pop(); node !== undefined; node = marked.pop()) {
    for (const parent of parents.get(node) ?? []) {
      mark(parent)
    }
  }
  return {
    has: node => (inShadow(node) ? cone.has(node) : plain[node] === 1),
  }
}

export function subgraph(
  model: GraphQueryModel,
  source: number,
  targets: readonly number[],
  work: GraphQueryWork,
  cones: GraphConeCache = new Map(),
): GraphSubgraph {
  const context = model.contextOf(source)
  const to = context?.to ?? new Map<number, number>()
  const isTarget = new Set(targets)
  let cone = cones.get(context)
  if (!cone) {
    cone = contextCone(model, context, targets, work)
    cones.set(context, cone)
  }
  const roots = Array.from(listOf(model.roots, source)).filter(root =>
    cone.has(root),
  )
  const nodes: number[] = []
  const edges = new Map<number, number[]>()
  const seen = new Set(roots)
  const walk = [...roots].reverse()
  for (let node = walk.pop(); node !== undefined; node = walk.pop()) {
    nodes.push(node)
    if (isTarget.has(node)) {
      continue
    }
    const out: number[] = []
    for (const child of listOf(model.step, node)) {
      work.step()
      const next = to.get(child) ?? child
      if (cone.has(next)) {
        out.push(next)
        if (!seen.has(next)) {
          seen.add(next)
          walk.push(next)
        }
      }
    }
    edges.set(node, out)
  }
  return {
    source,
    roots,
    nodes,
    targets: nodes.filter(node => isTarget.has(node)),
    edges,
  }
}

export function shortest(
  graph: GraphSubgraph,
  work: GraphQueryWork,
): number[] | undefined {
  const previous = new Map<number, number>()
  const queue: number[] = []
  for (const root of graph.roots) {
    if (!previous.has(root)) {
      previous.set(root, -1)
      queue.push(root)
    }
  }
  const targets = new Set(graph.targets)
  for (let head = 0; head < queue.length; head++) {
    const node = queue[head] ?? 0
    work.step()
    if (targets.has(node)) {
      const path: number[] = []
      for (let at = node; at >= 0; at = previous.get(at) ?? -1) {
        path.push(at)
      }
      return path.reverse()
    }
    for (const next of graph.edges.get(node) ?? []) {
      if (!previous.has(next)) {
        previous.set(next, node)
        queue.push(next)
      }
    }
  }
  return undefined
}

export type GraphCondensed = {
  readonly componentOf: Map<number, number>
  readonly members: number[][]
  // Path counts of the components holding the kept nodes.
  readonly counts: ReadonlyMap<number, GraphCount>
  readonly longest: number[]
}

// A path crosses each strongly connected component once, entering and
// leaving it by the shortest way inside; so paths are finite and counted
// per route.
export async function condense(
  graph: GraphSubgraph,
  work: GraphQueryWork,
  keep: Iterable<number> = graph.roots,
  counted = true,
): Promise<GraphCondensed> {
  const local = new Map<number, number>()
  graph.nodes.forEach((node, at) => local.set(node, at))
  const lists = graph.nodes.map(node =>
    (graph.edges.get(node) ?? []).map(next => local.get(next) ?? 0),
  )
  work.step(graph.nodes.length)
  const componentOf = new Map<number, number>()
  const members: number[][] = []
  await forEachStronglyConnected(lists, component => {
    const index = members.length
    members.push(component.map(at => graph.nodes[at] ?? 0))
    for (const at of component) {
      componentOf.set(graph.nodes[at] ?? 0, index)
    }
  })
  const targets = new Set(graph.targets)
  const kept = new Set<number>()
  for (const node of keep) {
    kept.add(componentOf.get(node) ?? -1)
  }
  // Counts can have as many bits as there are nodes: drop each once all its
  // parents added it.
  const waiting = new Int32Array(members.length)
  for (const [node, edges] of graph.edges) {
    const from = componentOf.get(node)
    for (const next of edges) {
      const child = componentOf.get(next)
      if (child !== undefined && child !== from) {
        waiting[child] = (waiting[child] ?? 0) + 1
      }
    }
  }
  const live: GraphCount[] = []
  const counts = new Map<number, GraphCount>()
  const longest: number[] = []
  for (const [index, component] of members.entries()) {
    let count: GraphCount = 0
    let below = 0
    for (const node of component) {
      if (counted && targets.has(node)) {
        count = addCounts(count, 1)
      }
      const edges = graph.edges.get(node) ?? []
      work.step(edges.length)
      for (const next of edges) {
        const child = componentOf.get(next) ?? index
        if (child !== index) {
          if (counted) {
            count = addCounts(count, live[child] ?? 0)
          }
          below = Math.max(below, longest[child] ?? 0)
          waiting[child] = (waiting[child] ?? 1) - 1
          if (waiting[child] === 0) {
            live[child] = 0
          }
        }
      }
    }
    live.push(count)
    if (kept.has(index)) {
      counts.set(index, count)
    }
    longest.push(component.length + below)
  }
  return { componentOf, members, counts, longest }
}

/** The exact number of paths, and the most nodes one of them crosses. */
export async function countPaths(
  graph: GraphSubgraph,
  work: GraphQueryWork,
): Promise<GraphPathCount> {
  const { componentOf, counts, longest } = await condense(graph, work)
  let count: GraphCount = 0
  let most = 0
  for (const root of graph.roots) {
    const component = componentOf.get(root) ?? -1
    count = addCounts(count, counts.get(component) ?? 0)
    most = Math.max(most, longest[component] ?? 0)
  }
  return { count, longest: most }
}

function inside(
  graph: GraphSubgraph,
  componentOf: Map<number, number>,
  from: number,
  to: number,
  work: GraphQueryWork,
): number[] {
  if (from === to) {
    return [from]
  }
  const component = componentOf.get(from)
  const previous = new Map<number, number>([[from, -1]])
  const queue = [from]
  for (let head = 0; head < queue.length; head++) {
    const node = queue[head] ?? 0
    work.step()
    for (const next of graph.edges.get(node) ?? []) {
      if (componentOf.get(next) !== component || previous.has(next)) {
        continue
      }
      previous.set(next, node)
      if (next === to) {
        const path: number[] = []
        for (let at = next; at >= 0; at = previous.get(at) ?? -1) {
          path.push(at)
        }
        return path.reverse()
      }
      queue.push(next)
    }
  }
  return [from]
}

/**
 * Every path, streamed; refused up front with the exact count when listing
 * them all could outrun the budget, so a listing is never cut short.
 */
export async function* allPaths(
  graph: GraphSubgraph,
  work: GraphQueryWork,
): AsyncGenerator<number[]> {
  const { count, longest } = await countPaths(graph, work)
  const bound = listingBound(count, longest)
  if (bound > BigInt(work.left)) {
    throw new GraphPathsError(graph.source, count, bound, work.left)
  }
  yield* pathsWith(
    graph,
    await condense(graph, work),
    graph.roots,
    Number.POSITIVE_INFINITY,
    work,
  )
}

/** Paths from `roots` over a condensation already built, so many root sets share one. */
export async function* pathsWith(
  graph: GraphSubgraph,
  { componentOf, members }: GraphCondensed,
  roots: readonly number[],
  limit: number,
  work: GraphQueryWork,
): AsyncGenerator<number[]> {
  const targets = new Set(graph.targets)
  let left = limit
  type Choice = { exit: number; next: number | undefined }
  type Frame = { base: number; choices: Choice[]; at: number }
  // Each component's exits, and each route inside one, are found once.
  const exits = new Map<number, Choice[]>()
  const routes = new Map<number, Map<number, number[]>>()
  const routeOf = (entry: number, exit: number) => {
    let byExit = routes.get(entry)
    if (!byExit) {
      byExit = new Map()
      routes.set(entry, byExit)
    }
    let route = byExit.get(exit)
    if (!route) {
      route = inside(graph, componentOf, entry, exit, work)
      byExit.set(exit, route)
    }
    return route
  }
  const choicesOf = (entry: number) => {
    const component = componentOf.get(entry) ?? -1
    const known = exits.get(component)
    if (known) {
      return known
    }
    const choices: Choice[] = []
    for (const node of members[component] ?? []) {
      if (targets.has(node)) {
        choices.push({ exit: node, next: undefined })
      }
      for (const next of graph.edges.get(node) ?? []) {
        if (componentOf.get(next) !== component) {
          choices.push({ exit: node, next })
        }
      }
    }
    exits.set(component, choices)
    return choices
  }
  for (const root of roots) {
    const path: number[] = []
    const stack: Frame[] = [{ base: 0, choices: choicesOf(root), at: 0 }]
    const entries = [root]
    while (stack.length) {
      const frame = stack[stack.length - 1]
      const entry = entries[entries.length - 1] ?? 0
      if (!frame || frame.at === frame.choices.length) {
        stack.pop()
        entries.pop()
        continue
      }
      const choice = frame.choices[frame.at++]
      if (!choice) {
        continue
      }
      path.length = frame.base
      for (const node of routeOf(entry, choice.exit)) {
        path.push(node)
      }
      if (choice.next === undefined) {
        if (left-- <= 0) {
          return
        }
        work.step(path.length)
        yield path.slice()
        continue
      }
      stack.push({ base: path.length, choices: choicesOf(choice.next), at: 0 })
      entries.push(choice.next)
    }
  }
}
