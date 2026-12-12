import type {
  GraphAllListing,
  GraphBlock,
  GraphChain,
  GraphChained,
  GraphComponent,
  GraphCrossingEntry,
  GraphDominators,
  GraphItem,
  GraphPlace,
} from '../../src/query/graph-query.js'
import { type ReferenceWalk, stepsReference } from './test-walk-reference.js'

type State = readonly [source: number, node: number]

export type ReferenceGraph = { readonly states: readonly State[]; readonly edges: readonly (readonly [number, number])[] }

export type ReferenceReading = ReferenceGraph & { readonly roots: readonly number[] }

type ReferenceBlock = Pick<GraphBlock, 'nodes' | 'edges'> & {
  readonly crossings: readonly (readonly [from: number, into: number, node: number])[]
}

export type ReferencePaths = {
  /** Per target, the number of condensed paths from `source`; undefined past `most` steps of search. */
  counts(source: number, most: number): Map<number, bigint> | undefined
  /** Per target, every condensed path from `source` as its states, in path order and parallel edges in list order. */
  listings(source: number, most: number): Map<number, State[][]> | undefined
  /** The same, each path with the list entry of each of its edges. */
  listed(source: number, most: number): Map<number, ListedPath[]> | undefined
  reaches(source: number): boolean
  unresolved(source: number): number[]
  /** The unresolved nodes any of `sources` reaches, ascending. */
  caveat(sources: readonly number[]): number[]
  graph(source: number): ReferenceGraph | undefined
  /** Every state `sources` reach from their root states, in state order, with an edge per list entry, and the indices of the root states. */
  reading(sources: readonly number[]): ReferenceReading
  /** `read`'s states on a path from its own roots, by node, with the edges from them; crossings name the entered state's node. */
  block(read: number): ReferenceBlock
}

/** §6's `graph` items for `sources`, each source's graph checked against its blocks' union. */
export function referenceGraphItems(paths: ReferencePaths, sources: readonly number[]): GraphItem[] {
  const blocks = new Map<number, ReferenceBlock>()
  const blockOf = (read: number): ReferenceBlock => {
    const known = blocks.get(read) ?? paths.block(read)
    blocks.set(read, known)
    return known
  }
  const items: GraphItem[] = []
  const listed = new Set<number>()
  for (const source of sources) {
    const graph = paths.graph(source)
    if (!graph) {
      continue
    }
    const reads = [...new Set(graph.states.map(([read]) => read))].sort((a, b) => a - b)
    for (const read of reads.filter(read => !listed.has(read))) {
      const { nodes, edges, crossings } = blockOf(read)
      const ranked = crossings.map(([from, into, node]): [number, number, number] => [from, into, rankIn(blockOf(into), into, node)])
      items.push({ read, nodes, edges, crossings: ranked.sort((a, b) => a[0] - b[0] || a[1] - b[1] || a[2] - b[2]) })
      listed.add(read)
    }
    items.push({ source, reads })
    const rebuilt = rebuiltGraph(items, source)
    if (JSON.stringify(rebuilt) !== JSON.stringify(graph)) {
      throw new Error(`Source ${source}'s graph is not the union of its reads' blocks`)
    }
  }
  return items
}

/** §6: a source's graph from the blocks of its reads. */
export function rebuiltGraph(items: readonly GraphItem[], source: number): ReferenceGraph | undefined {
  const blocks = new Map<number, GraphBlock>()
  for (const item of items) {
    if ('read' in item) {
      blocks.set(item.read, item)
    } else if (item.source === source) {
      const offsets = new Map<number, number>()
      const states: State[] = []
      for (const read of item.reads) {
        offsets.set(read, states.length)
        states.push(...blockAt(blocks, read).nodes.map((node): State => [read, node]))
      }
      const offset = (read: number) => {
        const at = offsets.get(read)
        if (at === undefined) {
          throw new Error(`Read ${read} is crossed into but not among source ${source}'s reads`)
        }
        return at
      }
      const edges = item.reads.flatMap(read => {
        const block = blockAt(blocks, read)
        return [
          ...block.edges.map(([from, to]): [number, number] => [offset(read) + from, offset(read) + to]),
          ...block.crossings.map(([from, into, to]): [number, number] => [offset(read) + from, offset(into) + to]),
        ]
      })
      return { states, edges: edges.sort(compareStates) }
    }
  }
  return undefined
}

function rankIn(block: ReferenceBlock, read: number, node: number): number {
  const at = block.nodes.indexOf(node)
  if (at < 0) {
    throw new Error(`Node ${node} is entered but not in read ${read}'s block`)
  }
  return at
}

function blockAt(blocks: ReadonlyMap<number, GraphBlock>, read: number): GraphBlock {
  const block = blocks.get(read)
  if (!block) {
    throw new Error(`Read ${read} is not listed before its source`)
  }
  return block
}

export type ListedPath = { readonly states: readonly State[]; readonly entries: readonly number[] }

/** §6: each listing's paths as states, in path order, read back from the places of the listings up to it. */
export function expandedPlaces(listings: readonly GraphAllListing[]): State[][][] {
  const places: GraphPlace[] = []
  return listings.map(listing => {
    for (const place of listing.places) {
      for (const next of place.slice(2)) {
        if (next >= places.length) {
          throw new Error(`Place ${places.length} names place ${next}, not listed before it`)
        }
      }
      places.push(place)
    }
    const paths: State[][] = []
    const walk = (at: number, path: State[]) => {
      const place = places[at]
      if (!place) {
        throw new Error(`No place ${at}`)
      }
      const [read, node, ...next] = place
      const states: State[] = [...path, [read, node]]
      if (node === listing.target) {
        paths.push(states)
      }
      for (const each of next) {
        walk(each, states)
      }
    }
    for (const start of listing.starts) {
      walk(start, [])
    }
    return paths.sort(comparePaths)
  })
}

type Prefix = { readonly state: State; readonly next: Map<string, { readonly prefix: Prefix; readonly entries: Set<number> }> }

/** §6's places of listed paths: each prefix's state and the places of its one-state extensions, equal ones once; checked to read back. */
export function placedPaths(items: readonly { readonly source: number; readonly target: number; readonly paths: readonly ListedPath[] }[]): GraphAllListing[] {
  const firsts = new Map<string, Prefix>()
  const startsOf = new Map<number, Map<string, Prefix>>()
  const key = (state: State) => state.join()
  for (const { source, paths } of items) {
    const starts = startsOf.get(source) ?? new Map<string, Prefix>()
    startsOf.set(source, starts)
    for (const { states, entries } of paths) {
      const first = stateAt(states, 0)
      let prefix = firsts.get(key(first)) ?? { state: first, next: new Map() }
      firsts.set(key(first), prefix)
      starts.set(key(first), prefix)
      for (let at = 1; at < states.length; at++) {
        const state = stateAt(states, at)
        const next = prefix.next.get(key(state)) ?? { prefix: { state, next: new Map() }, entries: new Set<number>() }
        prefix.next.set(key(state), next)
        const entry = entries[at - 1]
        if (entry === undefined) {
          throw new Error(`No list entry before state ${at}`)
        }
        next.entries.add(entry)
        prefix = next.prefix
      }
    }
  }
  const ids = new Map<string, number>()
  const idOf = new Map<Prefix, number>()
  const placed = items.map(({ source, target, paths }) => {
    const places: GraphPlace[] = []
    const number = (prefix: Prefix): number => {
      const known = idOf.get(prefix)
      if (known !== undefined) {
        return known
      }
      const next = [...prefix.next.values()]
        .sort((a, b) => compareStates(a.prefix.state, b.prefix.state))
        .flatMap(({ prefix, entries }) => {
          const id = number(prefix)
          return Array.from({ length: entries.size }, () => id)
        })
      const written = `${key(prefix.state)}|${next.join()}`
      let id = ids.get(written)
      if (id === undefined) {
        id = ids.size
        ids.set(written, id)
        places.push([...prefix.state, ...next])
      }
      idOf.set(prefix, id)
      return id
    }
    const starts = [...(startsOf.get(source) ?? new Map<string, Prefix>()).values()]
      .sort((a, b) => compareStates(a.state, b.state))
      .map(number)
    return { source, target, count: paths.length, places, starts }
  })
  const expected = items.map(({ paths }) => paths.map(path => path.states))
  if (JSON.stringify(expandedPlaces(placed)) !== JSON.stringify(expected)) {
    throw new Error('Places do not read back as their paths')
  }
  return placed
}

/** §6: each listing's paths as states, read back from the chains of the listings up to it. */
export function expandedPaths(listings: readonly GraphChained[]): State[][][] {
  const chains: GraphChain[] = []
  return listings.map(listing => {
    for (const chain of listing.chains) {
      const next = chain[2]
      if (next !== undefined && next >= chains.length) {
        throw new Error(`Chain ${chains.length} names chain ${next}, not listed before it`)
      }
      chains.push(chain)
    }
    return listing.paths.map(head => {
      const states: State[] = []
      for (let at: number | undefined = head; at !== undefined; ) {
        const chain: GraphChain | undefined = chains[at]
        if (!chain) {
          throw new Error(`No chain ${at}`)
        }
        states.push([chain[0], chain[1]])
        at = chain[2]
      }
      return states
    })
  })
}

/** §6's chains of listed paths: per listing, per path from its last state back, each suffix not listed before; checked to read back. */
export function chainedPaths(listings: readonly (readonly (readonly State[])[])[]): GraphChained[] {
  const ids = new Map<string, number>()
  const chained = listings.map(paths => {
    const chains: GraphChain[] = []
    const heads = paths.map(path => {
      let next: number | undefined
      for (let at = path.length - 1; at >= 0; at--) {
        const [read, node] = stateAt(path, at)
        const chain: GraphChain = next === undefined ? [read, node] : [read, node, next]
        const key = chain.join()
        next = ids.get(key)
        if (next === undefined) {
          next = ids.size
          ids.set(key, next)
          chains.push(chain)
        }
      }
      if (next === undefined) {
        throw new Error('A listed path has no states')
      }
      return next
    })
    return { chains, paths: heads }
  })
  if (JSON.stringify(expandedPaths(chained)) !== JSON.stringify(listings)) {
    throw new Error('Chains do not read back as their paths')
  }
  return chained
}

function compareStates(a: State, b: State): number {
  return a[0] - b[0] || a[1] - b[1]
}

function comparePaths(a: readonly State[], b: readonly State[]): number {
  if (a.length !== b.length) {
    return a.length - b.length
  }
  for (let at = 0; at < a.length; at++) {
    const by = compareStates(stateAt(a, at), stateAt(b, at))
    if (by) {
      return by
    }
  }
  return 0
}

/** `graph`'s states with a path of 1 to `depth` edges from a state at a node of `targets`, or to one with `'to'`. */
export function nearTargets(
  graph: ReferenceGraph,
  targets: ReadonlySet<number>,
  depth: number,
  direction: 'from' | 'to',
  within?: ReadonlySet<number>,
): number[] {
  const edges = new Map<number, number[]>()
  for (const [from, to] of graph.edges) {
    if (within && !within.has(graph.states[from]?.[1] ?? -1)) {
      continue
    }
    const [tail, head] = direction === 'from' ? [from, to] : [to, from]
    edges.set(tail, [...(edges.get(tail) ?? []), head])
  }
  const at = graph.states.flatMap(([, node], index) => (targets.has(node) ? [index] : []))
  return stepsReference(edges, at, depth, graph.states.length)
}

/** §1's reading graph of `sources`, crossed under `cross`, and §4.4–4.5's paths over it, by search. */
export function referencePaths(
  walk: ReferenceWalk,
  sources: readonly number[],
  targets: readonly number[],
  cross: GraphCrossingEntry | undefined,
  isUnresolved: (node: number) => boolean,
  within?: ReadonlySet<number>,
): ReferencePaths {
  const passes = (node: number) => within?.has(node) ?? true
  const states: State[] = []
  const ids = new Map<string, number>()
  const id = (source: number, node: number): number => {
    const key = `${source}:${node}`
    const known = ids.get(key)
    if (known !== undefined) {
      return known
    }
    states.push([source, node])
    ids.set(key, states.length - 1)
    return states.length - 1
  }
  const fromSources = new Set(walk.sources)
  const rootsOf = new Map<number, number[]>()
  const flaggedOf = new Map<number, readonly number[]>()
  for (const source of sources) {
    const walked = fromSources.has(source) ? [source] : walk.enter(source)
    flaggedOf.set(source, walked.filter(isUnresolved))
    const roots = new Set(walked.flatMap(each => walk.roots(each).map(root => id(each, root))))
    rootsOf.set(source, [...roots].sort((a, b) => a - b))
  }
  const out: number[][] = []
  const enteredOf: number[][] = []
  for (let at = 0; at < states.length; at++) {
    const [source, node] = stateAt(states, at)
    if (!passes(node)) {
      out.push([])
      enteredOf.push([])
      continue
    }
    const next = walk.steps(source, node).map(child => id(source, child))
    const read: number[] = []
    const into = cross === undefined ? undefined : walk.crossesInto(node)
    if (into !== undefined) {
      for (const entered of walk.enter(into)) {
        if (cross === 'all' || walk.name(entered) === walk.name(source)) {
          next.push(...walk.roots(entered).map(root => id(entered, root)))
          read.push(entered)
        }
      }
    }
    out.push(next)
    enteredOf.push(read)
  }
  const edgesOf = (at: number): readonly number[] => out[at] ?? []
  const reach = (from: readonly number[]): Set<number> => {
    const seen = new Set(from)
    const walking = [...from]
    for (let state = walking.pop(); state !== undefined; state = walking.pop()) {
      for (const next of edgesOf(state)) {
        if (!seen.has(next)) {
          seen.add(next)
          walking.push(next)
        }
      }
    }
    return seen
  }
  const reached = states.map((_, at) => reach([at]))
  const together = (a: number, b: number) => (reached[a]?.has(b) ?? false) && (reached[b]?.has(a) ?? false)
  const wanted = new Set(targets)
  const isTarget = (state: number) => wanted.has(stateAt(states, state)[1])
  const leads = states.map((_, at) => [...(reached[at] ?? [])].some(isTarget))

  // Shortest within the component, then least by state positions.
  const routes = new Map<string, number[]>()
  const canonical = (from: number, to: number): number[] => {
    const known = routes.get(`${from}:${to}`)
    if (known) {
      return known
    }
    const distance = new Map([[to, 0]])
    for (let layer = new Set([to]), depth = 1; layer.size; depth++) {
      const next = new Set<number>()
      for (let at = 0; at < states.length; at++) {
        if (!distance.has(at) && together(at, to) && edgesOf(at).some(each => layer.has(each))) {
          distance.set(at, depth)
          next.add(at)
        }
      }
      layer = next
    }
    const route = [from]
    for (let at = from; at !== to; ) {
      const left = distance.get(at) ?? 0
      const steps = edgesOf(at).filter(next => together(next, to) && distance.get(next) === left - 1)
      const best = steps.reduce((a, b) => (compareStates(stateAt(states, b), stateAt(states, a)) < 0 ? b : a))
      route.push(best)
      at = best
    }
    routes.set(`${from}:${to}`, route)
    return route
  }

  // Each component's run is its canonical route, over the earliest entry of parallel edges.
  const condensed = (path: readonly number[], entries: readonly number[]): boolean => {
    let start = 0
    for (let at = 1; at <= path.length; at++) {
      const first = path[start] ?? -1
      const state = path[at]
      if (state !== undefined && together(first, state)) {
        continue
      }
      const run = path.slice(start, at)
      if (canonical(first, run[run.length - 1] ?? first).join() !== run.join()) {
        return false
      }
      for (let step = start; step < at - 1; step++) {
        const from = path[step] ?? -1
        if (edgesOf(from).indexOf(path[step + 1] ?? -1) !== entries[step]) {
          return false
        }
      }
      start = at
    }
    return true
  }

  // Each condensed path from the source's roots to a target, with the list entry of each edge; false past `most` steps.
  const search = (source: number, most: number, found: (path: number[], entries: number[]) => void): boolean => {
    let left = most
    const path: number[] = []
    const entries: number[] = []
    const visit = (state: number): boolean => {
      if (--left < 0) {
        return false
      }
      path.push(state)
      if (isTarget(state) && condensed(path, entries)) {
        found([...path], [...entries])
      }
      const next = edgesOf(state)
      for (let entry = 0; entry < next.length; entry++) {
        const to = next[entry] ?? -1
        if (leads[to] && !path.includes(to)) {
          entries.push(entry)
          const within = visit(to)
          entries.pop()
          if (!within) {
            return false
          }
        }
      }
      path.pop()
      return true
    }
    for (const root of rootsOf.get(source) ?? []) {
      if (leads[root] && !visit(root)) {
        return false
      }
    }
    return true
  }

  const reachedFrom = (source: number) => reach(rootsOf.get(source) ?? [])
  const graphOn = (on: number[]): ReferenceGraph => {
    on.sort((a, b) => compareStates(stateAt(states, a), stateAt(states, b)))
    const index = new Map(on.map((state, at) => [state, at]))
    const edges: [number, number][] = []
    on.forEach((state, from) => {
      for (const next of edgesOf(state)) {
        const to = index.get(next)
        if (to !== undefined) {
          edges.push([from, to])
        }
      }
    })
    edges.sort(compareStates)
    return { states: on.map(state => stateAt(states, state)), edges }
  }
  const caveat = (sources: readonly number[]): number[] =>
    [
      ...new Set(
        sources.flatMap(source => {
          const reached = [...reachedFrom(source)]
          return [
            ...reached.map(state => stateAt(states, state)[1]).filter(passes),
            ...(flaggedOf.get(source) ?? []),
            ...reached.flatMap(state => enteredOf[state] ?? []),
          ].filter(isUnresolved)
        }),
      ),
    ].sort((a, b) => a - b)
  return {
    counts(source, most) {
      const found = new Map<number, bigint>()
      const searched = search(source, most, path => {
        const node = stateAt(states, path[path.length - 1] ?? -1)[1]
        found.set(node, (found.get(node) ?? 0n) + 1n)
      })
      return searched ? found : undefined
    },
    listings(source, most) {
      const found = this.listed(source, most)
      return found && new Map([...found].map(([target, paths]) => [target, paths.map(path => [...path.states])]))
    },
    listed(source, most) {
      const found = new Map<number, { states: State[]; entries: number[] }[]>()
      const searched = search(source, most, (path, entries) => {
        const node = stateAt(states, path[path.length - 1] ?? -1)[1]
        const listed = found.get(node) ?? []
        listed.push({ states: path.map(state => stateAt(states, state)), entries })
        found.set(node, listed)
      })
      if (!searched) {
        return undefined
      }
      const order = (a: { states: State[]; entries: number[] }, b: { states: State[]; entries: number[] }): number => {
        const by = comparePaths(a.states, b.states)
        if (by) {
          return by
        }
        for (let at = 0; at < a.entries.length; at++) {
          const by = (a.entries[at] ?? 0) - (b.entries[at] ?? 0)
          if (by) {
            return by
          }
        }
        return 0
      }
      return new Map([...found].map(([target, paths]) => [target, paths.sort(order)]))
    },
    reaches: source => [...reachedFrom(source)].some(isTarget),
    unresolved: source => caveat([source]),
    caveat,
    graph(source) {
      const on = [...reachedFrom(source)].filter(state => leads[state])
      return on.length ? graphOn(on) : undefined
    },
    reading(sources) {
      const roots = sources.flatMap(source => rootsOf.get(source) ?? [])
      const graph = graphOn([...reach(roots)])
      const rooted = new Set(roots.map(root => String(stateAt(states, root))))
      return { ...graph, roots: graph.states.flatMap((state, at) => (rooted.has(String(state)) ? [at] : [])) }
    },
    block(read) {
      const roots = walk.roots(read).map(root => {
        const id = ids.get(`${read}:${root}`)
        if (id === undefined) {
          throw new Error(`Read ${read}'s root ${root} is no state`)
        }
        return id
      })
      const on = [...reach(roots)].filter(state => leads[state] && stateAt(states, state)[0] === read)
      on.sort((a, b) => compareStates(stateAt(states, a), stateAt(states, b)))
      const index = new Map(on.map((state, at) => [state, at]))
      const edges: [number, number][] = []
      const crossings: [number, number, number][] = []
      on.forEach((state, from) => {
        for (const next of edgesOf(state)) {
          const [into, node] = stateAt(states, next)
          const to = index.get(next)
          if (to !== undefined) {
            edges.push([from, to])
          } else if (into !== read && leads[next]) {
            crossings.push([from, into, node])
          }
        }
      })
      edges.sort(compareStates)
      return { nodes: on.map(state => stateAt(states, state)[1]), edges, crossings }
    },
  }
}

function stateAt(states: readonly State[], at: number): State {
  const state = states[at]
  if (state === undefined) {
    throw new Error(`No state ${at}`)
  }
  return state
}

export type ReferenceWhy = { readonly package: number; readonly source?: number; readonly paths: State[][] }

/**
 * §5's `why` by search: per package, and per source for `bySource`, every path to one of its
 * dependencies in path order; undefined past `most` steps of search.
 */
export function referenceWhy(
  paths: ReferencePaths,
  sources: readonly number[],
  dependencies: ReadonlyMap<number, readonly number[]>,
  most: number,
): { readonly together: ReferenceWhy[]; readonly bySource: ReferenceWhy[] } | undefined {
  const listed = new Map<number, Map<number, State[][]>>()
  for (const source of sources) {
    const found = paths.listings(source, most)
    if (!found) {
      return undefined
    }
    listed.set(source, found)
  }
  const partitioned = (bySource: boolean): ReferenceWhy[] => {
    const found: ReferenceWhy[] = []
    for (const [pkg, named] of [...dependencies].sort(([a], [b]) => a - b)) {
      for (const partition of bySource ? sources.map(source => [source]) : [sources]) {
        // A path two sources share is one path; its parallel copies are kept.
        const merged = new Map<string, State[][]>()
        for (const source of partition) {
          const own = new Map<string, State[][]>()
          for (const path of named.flatMap(dependency => listed.get(source)?.get(dependency) ?? [])) {
            const key = JSON.stringify(path)
            own.set(key, [...(own.get(key) ?? []), path])
          }
          for (const [key, copies] of own) {
            if ((merged.get(key)?.length ?? 0) < copies.length) {
              merged.set(key, copies)
            }
          }
        }
        const all = [...merged.values()].flat().sort(comparePaths)
        if (all.length > 0) {
          found.push({ package: pkg, ...(bySource ? { source: partition[0] } : {}), paths: all })
        }
      }
    }
    return found
  }
  return { together: partitioned(false), bySource: partitioned(true) }
}

function first<T>(list: readonly T[]): T {
  const [head] = list
  if (head === undefined) {
    throw new Error('A component is never empty')
  }
  return head
}

/** The strongly connected components of the graphs' union with a cycle, by mutual reachability: those within one read grouped by their nodes, more states first, then by first state. */
export function referenceComponents(graphs: readonly ReferenceGraph[]): GraphComponent[] {
  const keyed = new Map<string, State>()
  const next = new Map<string, Set<string>>()
  for (const { states, edges } of graphs) {
    for (const state of states) {
      keyed.set(String(state), state)
      next.set(String(state), next.get(String(state)) ?? new Set())
    }
    for (const [from, to] of edges) {
      next.get(String(states[from]))?.add(String(states[to]))
    }
  }
  const reachedFrom = (start: string): Set<string> => {
    const seen = new Set<string>()
    const stack = [...(next.get(start) ?? [])]
    for (let key = stack.pop(); key !== undefined; key = stack.pop()) {
      if (!seen.has(key)) {
        seen.add(key)
        stack.push(...(next.get(key) ?? []))
      }
    }
    return seen
  }
  const reach = new Map([...keyed.keys()].map(key => [key, reachedFrom(key)]))
  const placed = new Set<string>()
  const across: State[][] = []
  const within = new Map<string, { nodes: number[]; reads: number[] }>()
  for (const key of keyed.keys()) {
    if (placed.has(key) || !reach.get(key)?.has(key)) {
      continue
    }
    const states: State[] = []
    for (const other of keyed.keys()) {
      const state = keyed.get(other)
      if (state && (other === key || (reach.get(key)?.has(other) && reach.get(other)?.has(key)))) {
        placed.add(other)
        states.push(state)
      }
    }
    states.sort(compareStates)
    const reads = new Set(states.map(([read]) => read))
    const [read] = reads
    if (reads.size > 1 || read === undefined) {
      across.push(states)
      continue
    }
    const nodes = states.map(([, node]) => node)
    const group = within.get(String(nodes)) ?? { nodes, reads: [] }
    group.reads.push(read)
    within.set(String(nodes), group)
  }
  const sized: [size: number, first: State, item: GraphComponent][] = [
    ...across.map((states): [number, State, GraphComponent] => [states.length, first(states), { states }]),
    ...[...within.values()].map(({ nodes, reads }): [number, State, GraphComponent] => {
      const sorted = reads.sort((a, b) => a - b)
      return [nodes.length, [first(sorted), first(nodes)], { reads: sorted, nodes }]
    }),
  ]
  return sized.sort((a, b) => b[0] - a[0] || compareStates(a[1], b[1])).map(([, , item]) => item)
}

/** Per target, and per source with `bySource`, the states other than the target's that every path from the root states to it passes, by the General Step: those whose removal leaves it unreached. */
export function referenceDominators(paths: ReferencePaths, sources: readonly number[], targets: readonly number[], bySource: boolean): GraphDominators[] {
  const parts = bySource ? sources.map(source => ({ source, from: [source] })) : [{ source: undefined, from: sources }]
  const found = parts.flatMap(({ source, from }) => {
    const { states, edges, roots } = paths.reading(from)
    const next = states.map((): number[] => [])
    for (const [edgeFrom, to] of edges) {
      next[edgeFrom]?.push(to)
    }
    const reached = (avoided: number): Set<number> => {
      const seen = new Set<number>()
      const walk = roots.filter(root => root !== avoided)
      for (let state = walk.pop(); state !== undefined; state = walk.pop()) {
        if (!seen.has(state)) {
          seen.add(state)
          walk.push(...(next[state] ?? []).filter(to => to !== avoided))
        }
      }
      return seen
    }
    const all = reached(-1)
    const dominates = (by: number, of: (state: number) => boolean): boolean => ![...reached(by)].some(of)
    return targets.flatMap(target => {
      const ofTarget = (state: number): boolean => states[state]?.[1] === target
      if (![...all].some(ofTarget)) {
        return []
      }
      const dominators = [...all].filter(state => !ofTarget(state) && dominates(state, ofTarget))
      const above = (state: number): number => dominators.filter(by => by !== state && dominates(by, at => at === state)).length
      const nearestFirst = dominators.map(state => ({ state, above: above(state) })).sort((a, b) => b.above - a.above)
      return [{ source, target, dominators: nearestFirst.map(({ state }) => stateAt(states, state)) }]
    })
  })
  const chained = chainedPaths(found.map(({ dominators }) => (dominators.length ? [dominators] : [])))
  return found.map(({ source, target }, index) => {
    const { chains = [], paths: [nearest] = [] } = chained[index] ?? {}
    return { chains, ...(nearest === undefined ? {} : { dominators: nearest }), ...(source === undefined ? {} : { source }), target }
  })
}
