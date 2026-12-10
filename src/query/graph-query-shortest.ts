import { GraphIntoPathsIndex } from './graph-query-members.js'
import { listOf } from './graph-query-model.js'

import type { GraphCount, GraphPathRestrictor } from './graph-query-counts.js'
import type {
  GraphCrossingEntry,
  GraphCrossings,
  GraphSegment,
} from './graph-query-members.js'
import type { GraphQueryModel, GraphQueryWork } from './graph-query-model.js'
import type { GraphCondensed, GraphSubgraph } from './graph-query-paths.js'

/** Listing the first paths could cost more than the budget left. */
export class GraphShortestPathsError extends Error {
  constructor(
    readonly bound: bigint,
    readonly budget: number,
  ) {
    super(`The first paths need up to ${bound} steps; ${budget} are left`)
  }
}

type Choice = { readonly exit: number; readonly next: number | undefined; readonly times: number }

type Item = {
  readonly into: number
  readonly at: number
  readonly length: number
  readonly bound: number
  readonly tokens: readonly number[]
  // The into and tokens, then an entry's root: entries of one source part there.
  readonly key: readonly number[]
  readonly times: number
  readonly done: boolean
  readonly order: number
}

/**
 * Canonical path order: fewer nodes first, then the lower `into`, then by
 * the path read from it, a segment's walk source before its nodes.
 */
export function compareShortest(a: readonly GraphSegment[], b: readonly GraphSegment[]): number {
  return (
    nodeCount(a) - nodeCount(b) ||
    (a[0]?.into ?? -1) - (b[0]?.into ?? -1) ||
    compareTokens(tokensOf(a), tokensOf(b))
  )
}

function nodeCount(path: readonly GraphSegment[]): number {
  return path.reduce((sum, segment) => sum + segment.nodes.length, 0)
}

function tokensOf(path: readonly GraphSegment[]): number[] {
  return path.flatMap(segment => [-1 - segment.source, ...segment.nodes])
}

function compareTokens(x: readonly number[], y: readonly number[]): number {
  const shared = Math.min(x.length, y.length)
  for (let at = 0; at < shared; at++) {
    const order = (x[at] ?? 0) - (y[at] ?? 0)
    if (order) {
      return order
    }
  }
  return x.length - y.length
}

function before(a: Item, b: Item): boolean {
  return (a.bound - b.bound || compareTokens(a.key, b.key) || a.order - b.order) < 0
}

function push(heap: Item[], item: Item): void {
  heap.push(item)
  for (let at = heap.length - 1; at > 0; ) {
    const up = (at - 1) >> 1
    const parent = heap[up]
    if (!parent || !before(item, parent)) {
      break
    }
    heap[at] = parent
    heap[up] = item
    at = up
  }
}

function pop(heap: Item[]): Item | undefined {
  const top = heap[0]
  const last = heap.pop()
  if (!top || !last || !heap.length) {
    return top
  }
  heap[0] = last
  for (let at = 0; ; ) {
    const left = 2 * at + 1
    const right = left + 1
    let least = at
    const leftItem = heap[left]
    const rightItem = heap[right]
    if (leftItem && before(leftItem, heap[least] ?? last)) {
      least = left
    }
    if (rightItem && before(rightItem, heap[least] ?? last)) {
      least = right
    }
    if (least === at) {
      break
    }
    heap[at] = heap[least] ?? last
    heap[least] = last
    at = least
  }
  return top
}

/**
 * One target's paths from each `into`: the paths of the full listing, under
 * the same cycle restrictor, found shortest first without listing the rest.
 */
export class GraphShortestPaths {
  private readonly trees = new Map<number, Map<number, number>>()
  private readonly choices = new Map<number, Choice[]>()
  private readonly rest = new Map<number, number>()
  private readonly sinks: ReadonlySet<number>
  private widest = 0

  private constructor(
    readonly model: GraphQueryModel,
    private readonly graph: GraphSubgraph,
    private readonly condensed: GraphCondensed,
    private readonly starts: ReadonlyMap<number, readonly number[]>,
    private readonly entryBase: number,
    private readonly entrySources: readonly number[],
    readonly counted: boolean,
  ) {
    this.sinks = new Set(graph.targets)
  }

  static async build(
    model: GraphQueryModel,
    crossings: GraphCrossings,
    targets: readonly number[],
    work: GraphQueryWork,
    entry: GraphCrossingEntry,
    options: { readonly total?: boolean; readonly restrictor?: GraphPathRestrictor } = {},
  ): Promise<GraphShortestPaths> {
    const restrictor = options.restrictor ?? 'sccOnce'
    if (restrictor !== 'sccOnce') {
      throw new Error(`No restrictor ${String(restrictor)}`)
    }
    const counted = options.total ?? false
    const index = await GraphIntoPathsIndex.build(model, crossings, targets, work, entry, counted)
    const starts = new Map<number, readonly number[]>()
    for (const [into, { roots }] of index.answers) {
      starts.set(into, roots)
    }
    const shortest = new GraphShortestPaths(
      model,
      index.graph,
      index.condensed,
      starts,
      index.entryBase,
      index.entrySources,
      counted,
    )
    shortest.measure(work)
    return shortest
  }

  /** The intos with a path to the target, in order. */
  intos(): number[] {
    return [...this.starts.keys()]
      .filter(into => this.starts.get(into)?.some(start => this.rest.has(start)))
      .sort((a, b) => a - b)
  }

  /** The exact number of the `into`'s paths, when built to count them. */
  total(into: number): GraphCount | undefined {
    if (!this.counted) {
      return undefined
    }
    const { componentOf, counts } = this.condensed
    let total = 0n
    for (const start of this.starts.get(into) ?? []) {
      total += BigInt(counts.get(componentOf.get(start) ?? -1) ?? 0)
    }
    return total
  }

  /** The most steps listing the first `k` paths from `intos` can take. */
  bound(intos: readonly number[], k: number): bigint {
    const { componentOf, longest } = this.condensed
    let most = 0
    for (const into of intos) {
      for (const start of this.starts.get(into) ?? []) {
        most = Math.max(most, longest[componentOf.get(start) ?? -1] ?? 0)
      }
    }
    return BigInt(k) * BigInt(most) * BigInt(1 + this.widest * (2 * most + 1))
  }

  /** The first `k` paths from any of `intos`, in canonical order. */
  async *paths(
    intos: readonly number[],
    k: number,
    work: GraphQueryWork,
  ): AsyncGenerator<GraphSegment[]> {
    const heap: Item[] = []
    let order = 0
    const add = (
      into: number,
      at: number,
      length: number,
      rest: number,
      tokens: number[],
      times: number,
      done: boolean,
    ) => {
      const key = at >= this.entryBase ? [into, ...tokens, this.rootOf(at)] : [into, ...tokens]
      push(heap, { into, at, length, bound: length + rest, tokens, key, times, done, order: order++ })
    }
    for (const into of [...new Set(intos)].sort((a, b) => a - b)) {
      const seen = new Map<number, number>()
      for (const start of this.starts.get(into) ?? []) {
        seen.set(start, (seen.get(start) ?? 0) + 1)
      }
      for (const [start, times] of seen) {
        const rest = this.rest.get(start)
        if (rest !== undefined) {
          add(into, start, 0, rest, [this.token(start)], times, false)
        }
      }
    }
    let left = k
    for (let item = pop(heap); item && left > 0; item = pop(heap)) {
      work.step()
      if (item.done) {
        for (let copy = 0; copy < item.times && left > 0; copy++, left--) {
          yield this.segments(item.into, item.tokens)
        }
        continue
      }
      for (const { exit, next, times } of this.choicesOf(item.at, work)) {
        const route = this.routeOf(item.at, exit, work)
        work.step(route.length + item.tokens.length)
        const tokens = [...item.tokens]
        let length = item.length
        for (let at = 1; at < route.length; at++) {
          const id = route[at] ?? 0
          tokens.push(this.token(id))
          length += this.weight(id)
        }
        const copies = Math.min(item.times * times, k)
        if (next === undefined) {
          add(item.into, exit, length, 0, tokens, copies, true)
          continue
        }
        const rest = this.rest.get(next)
        if (rest === undefined) {
          continue
        }
        tokens.push(this.token(next))
        length += this.weight(next)
        add(item.into, next, length, rest, tokens, copies, false)
      }
    }
  }

  private rootOf(entered: number): number {
    return (this.graph.edges.get(entered)?.[0] ?? 0) % this.model.size
  }

  private token(id: number): number {
    return id >= this.entryBase ? -1 - (this.entrySources[id - this.entryBase] ?? 0) : id % this.model.size
  }

  private weight(id: number): number {
    return id >= this.entryBase ? 0 : 1
  }

  private segments(into: number, tokens: readonly number[]): GraphSegment[] {
    const segments: { into: number; source: number; nodes: number[] }[] = []
    for (const token of tokens) {
      const last = segments[segments.length - 1]
      if (token < 0) {
        const through = last?.nodes[last.nodes.length - 1]
        segments.push({
          into: through === undefined ? into : (this.model.subjectOf[through] ?? -1),
          source: -1 - token,
          nodes: [],
        })
      } else {
        last?.nodes.push(token)
      }
    }
    return segments
  }

  private choicesOf(entered: number, work: GraphQueryWork): Choice[] {
    const { componentOf, members } = this.condensed
    const component = componentOf.get(entered) ?? -1
    const known = this.choices.get(component)
    if (known) {
      return known
    }
    const found: Choice[] = []
    for (const node of members[component] ?? []) {
      const edges = this.graph.edges.get(node) ?? []
      work.step(edges.length + 1)
      if (this.sinks.has(node)) {
        found.push({ exit: node, next: undefined, times: 1 })
      }
      const times = new Map<number, number>()
      for (const next of edges) {
        if (componentOf.get(next) !== component) {
          times.set(next, (times.get(next) ?? 0) + 1)
        }
      }
      for (const [next, count] of times) {
        found.push({ exit: node, next, times: count })
      }
    }
    this.choices.set(component, found)
    return found
  }

  // The first-found tree of the shortest routes inside the component, as
  // `inside` finds them one exit at a time.
  private treeOf(entered: number, work: GraphQueryWork): Map<number, number> {
    let previous = this.trees.get(entered)
    if (previous) {
      return previous
    }
    const { componentOf } = this.condensed
    const component = componentOf.get(entered)
    previous = new Map([[entered, -1]])
    const queue = [entered]
    for (let head = 0; head < queue.length; head++) {
      const node = queue[head] ?? 0
      work.step()
      for (const next of this.graph.edges.get(node) ?? []) {
        if (componentOf.get(next) === component && !previous.has(next)) {
          previous.set(next, node)
          queue.push(next)
        }
      }
    }
    this.trees.set(entered, previous)
    return previous
  }

  private routeOf(entered: number, exit: number, work: GraphQueryWork): number[] {
    if (entered === exit) {
      return [entered]
    }
    const previous = this.treeOf(entered, work)
    const route: number[] = []
    for (let at = exit; at >= 0; at = previous.get(at) ?? -1) {
      route.push(at)
    }
    return route.reverse()
  }

  // Each entered node's fewest nodes to a target, components below first,
  // so the search widens only toward paths it will list.
  private measure(work: GraphQueryWork): void {
    const { componentOf, members } = this.condensed
    const entered = new Set<number>([...this.starts.values()].flat())
    for (const [node, edges] of this.graph.edges) {
      for (const next of edges) {
        if (componentOf.get(next) !== componentOf.get(node)) {
          entered.add(next)
        }
      }
    }
    for (const component of members.keys()) {
      const choices = this.choicesOf(members[component]?.[0] ?? -1, work)
      this.widest = Math.max(this.widest, choices.length)
      for (const node of members[component] ?? []) {
        if (!entered.has(node)) {
          continue
        }
        let fewest = Number.POSITIVE_INFINITY
        for (const { exit, next } of choices) {
          const route = this.routeOf(node, exit, work)
          let length = 0
          for (let at = 1; at < route.length; at++) {
            length += this.weight(route[at] ?? 0)
          }
          const below = next === undefined ? 0 : this.rest.get(next)
          if (below !== undefined) {
            fewest = Math.min(fewest, length + (next === undefined ? 0 : this.weight(next)) + below)
          }
        }
        if (fewest < Number.POSITIVE_INFINITY) {
          this.rest.set(node, fewest)
        }
      }
    }
  }
}
