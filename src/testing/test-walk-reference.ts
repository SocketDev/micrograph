import type { GraphCrossingEntry, GraphSegment } from '../query/graph-query.js'

type Fields = { readonly [name: string]: unknown }

export function fieldsAt(doc: readonly unknown[], at: number): Fields {
  const record = doc[at]
  return typeof record === 'object' && record !== null && !Array.isArray(record) ? { ...record } : {}
}

function numbers(value: unknown): number[] {
  return Array.isArray(value) ? value.filter(item => typeof item === 'number') : []
}

function numberOf(value: unknown): number | undefined {
  return typeof value === 'number' ? value : undefined
}

export type ReferenceWalk = {
  readonly size: number
  readonly sources: readonly number[]
  readonly intos: readonly number[]
  roots(source: number): readonly number[]
  steps(source: number, node: number): readonly number[]
  crossesInto(node: number): number | undefined
  enter(into: number): readonly number[]
  name(source: number): string | undefined
  naming(subject: number): readonly number[]
}

type WalkFields = {
  readonly type: string
  readonly from: string
  readonly roots: string
  readonly step: string
  readonly rewrite: string
  readonly pairFrom: string
  readonly pairTo: string
  readonly into: string
  readonly via: string
  readonly enter: string
  readonly match: string
  readonly subject: string
}

function referenceWalk(doc: readonly unknown[], fields: WalkFields): ReferenceWalk {
  const records = doc.map((_, at) => fieldsAt(doc, at))
  const of = (kind: string) => records.flatMap((record, at) => (record[fields.type] === kind ? [at] : []))
  const sources = of(fields.from)
  const rewrites = new Map<number, Map<number, number>>()
  for (const source of sources) {
    const to = new Map<number, number>()
    for (const pair of numbers(records[source]?.[fields.rewrite])) {
      const from = numberOf(records[pair]?.[fields.pairFrom])
      const target = numberOf(records[pair]?.[fields.pairTo])
      if (from !== undefined && target !== undefined) {
        to.set(from, target)
      }
    }
    rewrites.set(source, to)
  }
  const intos = new Set(of(fields.into))
  return {
    size: doc.length,
    sources,
    intos: [...intos],
    roots: source => numbers(records[source]?.[fields.roots]),
    steps: (source, node) => {
      const to = rewrites.get(source)
      return numbers(records[node]?.[fields.step]).map(child => to?.get(child) ?? child)
    },
    crossesInto: node => {
      const into = numberOf(records[node]?.[fields.via])
      return into !== undefined && intos.has(into) ? into : undefined
    },
    enter: into => numbers(records[into]?.[fields.enter]),
    name: source => {
      const name = records[source]?.[fields.match]
      return typeof name === 'string' ? name : undefined
    },
    naming: subject => records.flatMap((record, at) => (record[fields.subject] === subject ? [at] : [])),
  }
}

export function groupWalk(doc: readonly unknown[]): ReferenceWalk {
  return referenceWalk(doc, {
    type: 'type',
    from: 'dependencyGroup',
    roots: 'direct',
    step: 'dependsOn',
    rewrite: 'replacements',
    pairFrom: 'from',
    pairTo: 'to',
    into: 'member',
    via: 'member',
    enter: 'dependencyGroups',
    match: 'name',
    subject: 'package',
  })
}

export function routeWalk(doc: readonly unknown[]): ReferenceWalk {
  return referenceWalk(doc, {
    type: 'is',
    from: 'route',
    roots: 'starts',
    step: 'next',
    rewrite: 'detours',
    pairFrom: 'skip',
    pairTo: 'take',
    into: 'region',
    via: 'region',
    enter: 'routes',
    match: 'label',
    subject: 'place',
  })
}

// An edge into another walk source's roots carries the `into` it crosses.
type Edge = { readonly to: number; readonly into?: number }

type Graph = {
  readonly edges: Map<number, Edge[]>
  readonly targets: ReadonlySet<number>
}

type Condensed = {
  readonly componentOf: Map<number, number>
  readonly members: number[][]
  readonly counts: bigint[]
  countOf(node: number): bigint
}

// Each component after every component it reaches.
function condensed(graph: Graph, nodes: readonly number[]): Condensed {
  const index = new Map<number, number>()
  const low = new Map<number, number>()
  const onStack = new Set<number>()
  const stack: number[] = []
  const componentOf = new Map<number, number>()
  const members: number[][] = []
  const frames: { node: number; next: number }[] = []
  const open = (node: number) => {
    index.set(node, index.size)
    low.set(node, index.get(node) ?? 0)
    stack.push(node)
    onStack.add(node)
    frames.push({ node, next: 0 })
  }
  for (const root of nodes) {
    if (index.has(root)) {
      continue
    }
    open(root)
    for (let frame = frames.at(-1); frame; frame = frames.at(-1)) {
      const edge = (graph.edges.get(frame.node) ?? [])[frame.next++]
      if (edge) {
        if (!index.has(edge.to)) {
          open(edge.to)
        } else if (onStack.has(edge.to)) {
          low.set(frame.node, Math.min(low.get(frame.node) ?? 0, index.get(edge.to) ?? 0))
        }
        continue
      }
      frames.pop()
      const parent = frames.at(-1)
      if (parent) {
        low.set(parent.node, Math.min(low.get(parent.node) ?? 0, low.get(frame.node) ?? 0))
      }
      if (low.get(frame.node) === index.get(frame.node)) {
        const component: number[] = []
        for (let node = stack.pop(); node !== undefined; node = stack.pop()) {
          onStack.delete(node)
          componentOf.set(node, members.length)
          component.push(node)
          if (node === frame.node) {
            break
          }
        }
        members.push(component)
      }
    }
  }
  const counts: bigint[] = []
  for (const [at, component] of members.entries()) {
    let count = 0n
    for (const node of component) {
      if (graph.targets.has(node)) {
        count += 1n
      }
      for (const edge of graph.edges.get(node) ?? []) {
        const child = componentOf.get(edge.to) ?? at
        if (child !== at) {
          count += counts[child] ?? 0n
        }
      }
    }
    counts.push(count)
  }
  return {
    componentOf,
    members,
    counts,
    countOf: node => counts[componentOf.get(node) ?? -1] ?? 0n,
  }
}

// Edges tried in order, so ties go to the earlier edge.
function inside(graph: Graph, { componentOf }: Condensed, from: number, to: number): Edge[] {
  if (from === to) {
    return []
  }
  const component = componentOf.get(from)
  const previous = new Map<number, { from: number; edge: Edge }>()
  const queue = [from]
  const seen = new Set([from])
  for (let head = 0; head < queue.length; head++) {
    const node = queue[head] ?? 0
    for (const edge of graph.edges.get(node) ?? []) {
      if (componentOf.get(edge.to) !== component || seen.has(edge.to)) {
        continue
      }
      seen.add(edge.to)
      previous.set(edge.to, { from: node, edge })
      if (edge.to === to) {
        const way: Edge[] = []
        for (let at = previous.get(to); at; at = previous.get(at.from)) {
          way.push(at.edge)
        }
        return way.reverse()
      }
      queue.push(edge.to)
    }
  }
  throw new Error(`No way from ${from} to ${to} inside their component`)
}

// Each path from `entry`: through each component once, entering and leaving
// it by the shortest way inside; up to `most` of them.
function routes(graph: Graph, condensation: Condensed, entry: number, most: number): Edge[][] {
  const found: Edge[][] = []
  const from = (at: number, path: Edge[]): void => {
    const component = condensation.componentOf.get(at) ?? -1
    if (!condensation.counts[component]) {
      return
    }
    for (const exit of condensation.members[component] ?? []) {
      const way = [...path, ...inside(graph, condensation, at, exit)]
      if (graph.targets.has(exit)) {
        if (found.length >= most) {
          return
        }
        found.push(way)
      }
      for (const edge of graph.edges.get(exit) ?? []) {
        if (condensation.componentOf.get(edge.to) !== component) {
          from(edge.to, [...way, edge])
        }
      }
    }
  }
  from(entry, [{ to: entry }])
  return found
}

/** Each path ends at the first target it meets. */
export function sourcePaths(
  walk: ReferenceWalk,
  source: number,
  targets: readonly number[],
): { readonly count: bigint; list(most: number): number[][] } {
  const sinks = new Set(targets)
  const edges = new Map<number, Edge[]>()
  const roots = walk.roots(source)
  const pending = [...roots]
  for (let node = pending.pop(); node !== undefined; node = pending.pop()) {
    if (edges.has(node)) {
      continue
    }
    const out = sinks.has(node) ? [] : walk.steps(source, node).map(to => ({ to }))
    edges.set(node, out)
    pending.push(...out.map(edge => edge.to))
  }
  const graph = { edges, targets: sinks }
  const condensation = condensed(graph, roots)
  return {
    count: roots.reduce((sum, root) => sum + condensation.countOf(root), 0n),
    list: most => roots.flatMap(root => routes(graph, condensation, root, most).map(path => path.map(({ to }) => to))),
  }
}

export function crossingPaths(
  walk: ReferenceWalk,
  targets: readonly number[],
  entry: GraphCrossingEntry,
): { readonly counts: ReadonlyMap<number, bigint>; list(into: number, most: number): GraphSegment[][] } {
  const id = (source: number, node: number) => source * walk.size + node
  const edges = new Map<number, Edge[]>()
  const rootsOf = (source: number) => walk.roots(source).map(root => id(source, root))
  // A crossing enters each root of a walk source through a state of its
  // own, which no path lists.
  const entries = new Map<string, number>()
  const entering = (into: number, source: number, root: number) => {
    const key = `${into} ${source} ${root}`
    let state = entries.get(key)
    if (state === undefined) {
      state = -1 - entries.size
      entries.set(key, state)
      edges.set(state, [{ to: id(source, root) }])
    }
    return state
  }
  const sinks = new Set(walk.sources.flatMap(source => targets.map(target => id(source, target))))
  for (const source of walk.sources) {
    const name = walk.name(source)
    const pending = [...walk.roots(source)]
    for (let node = pending.pop(); node !== undefined; node = pending.pop()) {
      if (edges.has(id(source, node))) {
        continue
      }
      const out: Edge[] = []
      edges.set(id(source, node), out)
      if (sinks.has(id(source, node))) {
        continue
      }
      for (const child of walk.steps(source, node)) {
        out.push({ to: id(source, child) })
        pending.push(child)
      }
      const into = walk.crossesInto(node)
      if (into !== undefined) {
        for (const other of walk.enter(into)) {
          if (entry === 'all' || walk.name(other) === name) {
            out.push(...walk.roots(other).map(root => ({ to: entering(into, other, root), into })))
          }
        }
      }
    }
  }
  const graph = { edges, targets: sinks }
  const condensation = condensed(graph, walk.sources.flatMap(rootsOf))
  const counts = new Map<number, bigint>()
  for (const into of walk.intos) {
    const count = walk.enter(into).flatMap(rootsOf).reduce((sum, root) => sum + condensation.countOf(root), 0n)
    if (count) {
      counts.set(into, count)
    }
  }
  return {
    counts,
    list: (into, most) =>
      walk.enter(into).flatMap(rootsOf).flatMap(root =>
        routes(graph, condensation, root, most).map(path => {
          const segments: { into: number; source: number; nodes: number[] }[] = []
          let crossed: number | undefined = into
          for (const { to, into: crossing } of path) {
            if (to < 0) {
              crossed = crossing
            } else if (crossed !== undefined) {
              segments.push({ into: crossed, source: Math.floor(to / walk.size), nodes: [to % walk.size] })
              crossed = undefined
            } else {
              segments.at(-1)?.nodes.push(to % walk.size)
            }
          }
          return segments
        }),
      ),
  }
}

function nodeCount(path: readonly GraphSegment[]): number {
  return path.reduce((sum, segment) => sum + segment.nodes.length, 0)
}

function tokensOf(path: readonly GraphSegment[]): number[] {
  return path.flatMap(segment => [-1 - segment.source, ...segment.nodes])
}

/**
 * The order `chains` lists paths in: fewer nodes first, then the lower
 * `into`, then by the path read from it, a segment's walk source before
 * its nodes.
 */
export function compareChains(a: readonly GraphSegment[], b: readonly GraphSegment[]): number {
  const order = nodeCount(a) - nodeCount(b) || (a[0]?.into ?? -1) - (b[0]?.into ?? -1)
  if (order) {
    return order
  }
  const [x, y] = [tokensOf(a), tokensOf(b)]
  for (let at = 0; at < Math.min(x.length, y.length); at++) {
    const step = (x[at] ?? 0) - (y[at] ?? 0)
    if (step) {
      return step
    }
  }
  return x.length - y.length
}

export function stepEdges(doc: readonly unknown[], typeMember: string, kind: string, step: string): Map<number, number[]> {
  const edges = new Map<number, number[]>()
  doc.forEach((_, at) => {
    const fields = fieldsAt(doc, at)
    if (fields[typeMember] === kind) {
      edges.set(at, numbers(fields[step]))
    }
  })
  return edges
}

export function transposed(edges: Map<number, number[]>): Map<number, number[]> {
  const back = new Map<number, number[]>()
  for (const [from, targets] of edges) {
    for (const to of targets) {
      const into = back.get(to) ?? []
      into.push(from)
      back.set(to, into)
    }
  }
  return back
}

// ⋃ Eᵏ(seeds) for k from 1 to depth; past as many steps as nodes, no walk reaches a node first.
export function stepsReference(edges: Map<number, number[]>, seeds: readonly number[], depth: number, size: number): number[] {
  const found = new Set<number>()
  let image = new Set(seeds)
  for (let k = 1; k <= Math.min(depth, size); k++) {
    image = new Set([...image].flatMap(node => edges.get(node) ?? []))
    image.forEach(node => found.add(node))
  }
  return [...found].sort((a, b) => a - b)
}
