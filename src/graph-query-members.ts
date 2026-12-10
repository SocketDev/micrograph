import { addCounts, isZero } from './graph-query-counts.js'
import { listOf, nextTag } from './graph-query-model.js'
import {
  condense,
  contextCone,
  listingBound,
  pathsWith,
  sized,
} from './graph-query-paths.js'

import type { GraphCount } from './graph-query-counts.js'
import type { GraphQueryModel, GraphQueryWork } from './graph-query-model.js'
import type { GraphCondensed, GraphSubgraph } from './graph-query-paths.js'

/**
 * Which walk sources a crossing continues from: every one its `into` lists,
 * or only those whose `match` field equals the crossing source's. The spec
 * leaves this open, so it is chosen per query.
 */
export type GraphCrossingEntry = 'all' | 'matching'

/** A crossing node one walk identity reaches. */
export type GraphCrossingUse = {
  readonly identity: number
  readonly node: number
}

/** Each walk identity's crossings, and where each `into` is crossed into. */
export class GraphCrossings {
  private constructor(
    readonly byInto: ReadonlyMap<number, readonly GraphCrossingUse[]>,
    readonly byIdentity: ReadonlyMap<number, readonly number[]>,
  ) {}

  static async build(
    model: GraphQueryModel,
    work: GraphQueryWork,
  ): Promise<GraphCrossings> {
    const crossings: number[] = []
    for (let at = 0; at < model.size; at++) {
      if (model.crossing[at]) {
        crossings.push(at)
      }
    }
    const hits = await model.identityHits(crossings, work)
    const byInto = new Map<number, GraphCrossingUse[]>()
    for (const [identity, nodes] of hits) {
      for (const node of nodes) {
        const into = model.subjectOf[node] ?? -1
        const uses = byInto.get(into)
        if (uses) {
          uses.push({ identity, node })
        } else {
          byInto.set(into, [{ identity, node }])
        }
      }
    }
    return new GraphCrossings(byInto, hits)
  }
}

export function enteredFrom(
  model: GraphQueryModel,
  into: number,
  source: number,
  entry: GraphCrossingEntry,
): Int32Array {
  const sources = listOf(model.enter, into)
  if (entry === 'all') {
    return sources
  }
  const name = model.names[source]
  return sources.filter(other => model.names[other] === name)
}

/**
 * The walk sources that reach a target, through their own walk or through
 * crossings into sources that do: a fixpoint over the crossings, so
 * answers compose across them.
 */
async function leadingSources(
  model: GraphQueryModel,
  crossings: GraphCrossings,
  targets: readonly number[],
  work: GraphQueryWork,
  entry: GraphCrossingEntry,
): Promise<Set<number>> {
  const leading = new Set<number>()
  const pending: number[] = []
  const lead = (source: number) => {
    if (!leading.has(source)) {
      leading.add(source)
      pending.push(source)
    }
  }
  for (const identity of (await model.identityHits(targets, work)).keys()) {
    model.sourcesOf(identity).forEach(lead)
  }
  for (
    let source = pending.pop();
    source !== undefined;
    source = pending.pop()
  ) {
    for (const into of listOf(model.owners, source)) {
      for (const { identity, node } of crossings.byInto.get(into) ?? []) {
        work.step()
        for (const reader of model.sourcesOf(identity)) {
          if (
            !leading.has(reader) &&
            enteredFrom(
              model,
              model.subjectOf[node] ?? -1,
              reader,
              entry,
            ).includes(source)
          ) {
            lead(reader)
          }
        }
      }
    }
  }
  return leading
}

/** Whether an `into` reaches the targets, and the unresolved nodes its walks pass. */
export type GraphIntoAnswer = {
  readonly into: number
  readonly reaches: boolean
  readonly unresolved: Int32Array
}

/**
 * The walk nodes whose steps are not known: those the spec flags, and any a
 * host marks. Each may hide paths no answer can hold.
 */
export class GraphUnresolved {
  private constructor(
    readonly nodes: Int32Array,
    readonly hits: ReadonlyMap<number, readonly number[]>,
  ) {}

  static async load(
    model: GraphQueryModel,
    work: GraphQueryWork,
    marked: ArrayLike<number> = [],
  ): Promise<GraphUnresolved> {
    const found = new Set<number>()
    for (let at = 0; at < model.size; at++) {
      if (model.unresolved[at]) {
        found.add(at)
      }
    }
    for (let at = 0; at < marked.length; at++) {
      found.add(marked[at] ?? 0)
    }
    const nodes = Int32Array.from(found).sort()
    return new GraphUnresolved(nodes, await model.identityHits(nodes, work))
  }
}

/**
 * Per `into` of the walk's crossing, a yes or no, with the unresolved nodes
 * its walks pass through crossings as entered.
 */
export async function intoAnswers(
  model: GraphQueryModel,
  crossings: GraphCrossings,
  unresolved: GraphUnresolved,
  targets: readonly number[],
  work: GraphQueryWork,
  entry: GraphCrossingEntry,
): Promise<GraphIntoAnswer[]> {
  const cross = model.walk.cross
  if (!cross) {
    throw new Error(`Walk ${model.walk.name} crosses into nothing`)
  }
  const leading = await leadingSources(model, crossings, targets, work, entry)
  const pooled = model.scratch.take()
  const answers: GraphIntoAnswer[] = []
  try {
    for (const into of model.positionsOf(cross.into)) {
      const sources = listOf(model.enter, into)
      const reaches = sources.some(source => leading.has(source))
      const tag = nextTag(pooled)
      const passed = new Set<number>()
      const pending = Array.from(sources)
      for (const source of pending) {
        pooled.marks[source] = tag
      }
      for (let at = 0; at < pending.length; at++) {
        const source = pending[at] ?? 0
        const identity = model.identityOf[source] ?? -1
        work.step()
        for (const node of unresolved.hits.get(identity) ?? []) {
          passed.add(node)
        }
        for (const node of crossings.byIdentity.get(identity) ?? []) {
          const entered = enteredFrom(
            model,
            model.subjectOf[node] ?? -1,
            source,
            entry,
          )
          for (const next of entered) {
            if (pooled.marks[next] !== tag) {
              pooled.marks[next] = tag
              pending.push(next)
            }
          }
        }
      }
      answers.push({
        into,
        reaches,
        unresolved: Int32Array.from(passed).sort(),
      })
    }
  } finally {
    model.scratch.give(pooled)
  }
  return answers
}

/** An `into`'s paths to the targets: its count is exact, its paths listed on request. */
export type GraphIntoPaths = {
  readonly into: number
  readonly count: GraphCount
  readonly roots: readonly number[]
}

export class GraphIntoPathsError extends Error {
  constructor(
    readonly into: number,
    readonly count: GraphCount,
    readonly bound: bigint,
    readonly budget: number,
  ) {
    super(
      `Record ${into} has ${sized(count)} paths, which need up to ${sized(bound)} steps; ${budget} are left`,
    )
  }
}

/** A run of one walk source's walk, entered from `into`. */
export type GraphSegment = {
  readonly into: number
  readonly source: number
  readonly nodes: readonly number[]
}

/**
 * Every `into`'s paths to the targets, from one path sub-graph per walk
 * source that leads to them: a source's sub-graph ends at the targets and
 * at crossings into sources that lead there, and a crossing links to those
 * sources' roots instead of repeating their walks. Counts come from one
 * count over the linked sources, cycles through crossings crossed once.
 */
export class GraphIntoPathsIndex {
  private constructor(
    readonly model: GraphQueryModel,
    readonly graph: GraphSubgraph,
    readonly condensed: GraphCondensed,
    readonly answers: ReadonlyMap<number, GraphIntoPaths>,
    readonly sources: number,
  ) {}

  static async build(
    model: GraphQueryModel,
    crossings: GraphCrossings,
    targets: readonly number[],
    work: GraphQueryWork,
    entry: GraphCrossingEntry,
  ): Promise<GraphIntoPathsIndex> {
    const cross = model.walk.cross
    if (!cross) {
      throw new Error(`Walk ${model.walk.name} crosses into nothing`)
    }
    const sinks = new Set(targets)
    const leading = await leadingSources(model, crossings, targets, work, entry)
    const portalsOf = (source: number) =>
      (crossings.byIdentity.get(model.identityOf[source] ?? -1) ?? []).filter(
        node =>
          enteredFrom(model, model.subjectOf[node] ?? -1, source, entry).some(
            other => leading.has(other),
          ),
      )
    const { size } = model
    const at = (source: number, node: number) => source * size + node
    const edges = new Map<number, number[]>()
    const nodes: number[] = []
    const hits: number[] = []
    const rootsOf = new Map<number, number[]>()
    const links: { from: number; source: number }[] = []
    const cones = new Map<unknown, ReadonlySet<number>>()
    for (const source of [...leading].sort((a, b) => a - b)) {
      const context = model.contextOf(source)
      const to = context?.to ?? new Map<number, number>()
      const portals = portalsOf(source)
      const ends = [...targets, ...portals]
      const key = portals.length
        ? `${model.identityOf[source]} ${entry === 'matching' ? model.names[source] : ''}`
        : context
      let cone = cones.get(key)
      if (!cone) {
        cone = contextCone(model, context, ends, work)
        cones.set(key, cone)
      }
      const isPortal = new Set(portals)
      const roots = Array.from(listOf(model.roots, source)).filter(root =>
        cone.has(root),
      )
      rootsOf.set(
        source,
        roots.map(root => at(source, root)),
      )
      const seen = new Set(roots)
      const walk = [...roots].reverse()
      for (let node = walk.pop(); node !== undefined; node = walk.pop()) {
        const here = at(source, node)
        nodes.push(here)
        if (sinks.has(node)) {
          hits.push(here)
          edges.set(here, [])
          continue
        }
        const out: number[] = []
        for (const child of listOf(model.step, node)) {
          work.step()
          const next = to.get(child) ?? child
          if (cone.has(next)) {
            out.push(at(source, next))
            if (!seen.has(next)) {
              seen.add(next)
              walk.push(next)
            }
          }
        }
        edges.set(here, out)
        if (isPortal.has(node)) {
          const into = model.subjectOf[node] ?? -1
          for (const other of enteredFrom(model, into, source, entry)) {
            if (leading.has(other)) {
              links.push({ from: here, source: other })
            }
          }
        }
      }
    }
    for (const { from, source } of links) {
      const out = edges.get(from)
      for (const root of rootsOf.get(source) ?? []) {
        out?.push(root)
      }
    }
    const graph: GraphSubgraph = {
      source: -1,
      roots: [],
      nodes,
      targets: hits,
      edges,
    }
    const condensed = await condense(graph, work, [...rootsOf.values()].flat())
    const answers = new Map<number, GraphIntoPaths>()
    for (const into of model.positionsOf(cross.into)) {
      const roots: number[] = []
      for (const source of listOf(model.enter, into)) {
        roots.push(...(rootsOf.get(source) ?? []))
      }
      let count: GraphCount = 0
      for (const root of roots) {
        count = addCounts(
          count,
          condensed.counts.get(condensed.componentOf.get(root) ?? -1) ?? 0,
        )
      }
      if (!isZero(count)) {
        answers.set(into, { into, count, roots })
      }
    }
    return new GraphIntoPathsIndex(
      model,
      graph,
      condensed,
      answers,
      leading.size,
    )
  }

  /** Every path of the `into`, as segments; refused up front, with the exact count, past the budget. */
  async *paths(
    into: number,
    work: GraphQueryWork,
  ): AsyncGenerator<GraphSegment[]> {
    const answer = this.answers.get(into)
    if (!answer) {
      return
    }
    let longest = 0
    for (const root of answer.roots) {
      longest = Math.max(
        longest,
        this.condensed.longest[this.condensed.componentOf.get(root) ?? -1] ?? 0,
      )
    }
    const bound = listingBound(answer.count, longest)
    if (bound > BigInt(work.left)) {
      throw new GraphIntoPathsError(into, answer.count, bound, work.left)
    }
    const { size } = this.model
    for await (const path of pathsWith(
      this.graph,
      this.condensed,
      answer.roots,
      Number.POSITIVE_INFINITY,
      work,
    )) {
      const segments: { into: number; source: number; nodes: number[] }[] = []
      for (const node of path) {
        const source = Math.floor(node / size)
        const local = node - source * size
        const last = segments[segments.length - 1]
        if (last && last.source === source) {
          last.nodes.push(local)
        } else {
          const through = last?.nodes[last.nodes.length - 1]
          const entered =
            through === undefined ? into : (this.model.subjectOf[through] ?? -1)
          segments.push({ into: entered, source, nodes: [local] })
        }
      }
      yield segments
    }
  }
}
