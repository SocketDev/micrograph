import { addCounts, isZero } from './graph-query-counts.js'
import { listOf, nextTag } from './graph-query-model.js'
import {
  condense,
  listingBound,
  pathsWith,
  sized,
  unrewrittenCone,
  walkCone,
} from './graph-query-paths.js'

import { forEachStronglyConnected } from '../util/sharing.js'

import type { GraphCount } from './graph-query-counts.js'
import type { GraphQueryModel, GraphQueryWork } from './graph-query-model.js'
import type {
  GraphCondensed,
  GraphCone,
  GraphSubgraph,
} from './graph-query-paths.js'

const NO_CONE: GraphCone = { has: () => false }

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

  get held(): number {
    let held = 0
    for (const uses of this.byInto.values()) {
      held += 2 * uses.length + 1
    }
    for (const nodes of this.byIdentity.values()) {
      held += nodes.length + 1
    }
    return held
  }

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

  get held(): number {
    let held = this.nodes.length
    for (const hit of this.hits.values()) {
      held += hit.length + 1
    }
    return held
  }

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
  const answers: GraphIntoAnswer[] = []
  for (const into of model.positionsOf(cross.into)) {
    const sources = listOf(model.enter, into)
    answers.push({
      into,
      reaches: sources.some(source => leading.has(source)),
      unresolved: passedFrom(model, crossings, unresolved, sources, work, entry),
    })
  }
  return answers
}

/** The unresolved nodes the walks of `sources` pass, through crossings as entered. */
export function passedFrom(
  model: GraphQueryModel,
  crossings: GraphCrossings,
  unresolved: GraphUnresolved,
  sources: ArrayLike<number>,
  work: GraphQueryWork,
  entry: GraphCrossingEntry,
): Int32Array {
  const pooled = model.scratch.take()
  try {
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
        for (const next of enteredFrom(model, model.subjectOf[node] ?? -1, source, entry)) {
          if (pooled.marks[next] !== tag) {
            pooled.marks[next] = tag
            pending.push(next)
          }
        }
      }
    }
    return Int32Array.from(passed).sort()
  } finally {
    model.scratch.give(pooled)
  }
}

/** An `into`'s paths to the targets: its count is exact, or 0 when not counted. */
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
 * Every `into`'s paths to the targets, over one path graph of the walk
 * states that lead to them. A state is a context and what a crossing's
 * entry reads of its source, so walk sources alike in both share their
 * walk; a source on a cycle of crossings keeps a state of its own, so no
 * cycle forms that its walks lack. A crossing links, through one entry
 * node per entered source and root, to the roots of the sources it enters.
 * Counts come from one count over the graph, cycles crossed once.
 */
export class GraphIntoPathsIndex {
  private constructor(
    readonly model: GraphQueryModel,
    readonly graph: GraphSubgraph,
    readonly condensed: GraphCondensed,
    readonly answers: ReadonlyMap<number, GraphIntoPaths>,
    readonly sources: number,
    readonly entryBase: number,
    readonly entrySources: readonly number[],
    readonly counted: boolean,
  ) {}

  static async build(
    model: GraphQueryModel,
    crossings: GraphCrossings,
    targets: readonly number[],
    work: GraphQueryWork,
    entry: GraphCrossingEntry,
    counted = true,
  ): Promise<GraphIntoPathsIndex> {
    const cross = model.walk.cross
    if (!cross) {
      throw new Error(`Walk ${model.walk.name} crosses into nothing`)
    }
    const sinks = new Set(targets)
    const leading = await leadingSources(model, crossings, targets, work, entry)
    const sorted = [...leading].sort((a, b) => a - b)
    const keyOf = (source: number) =>
      entry === 'matching' ? (model.names[source] ?? '') : ''
    const portalSets = new Map<string, Set<number>>()
    const portalsFor = (source: number) => {
      const key = keyOf(source)
      let found = portalSets.get(key)
      if (!found) {
        found = new Set()
        for (let node = 0; node < model.size; node++) {
          if (
            model.crossing[node] &&
            enteredFrom(model, model.subjectOf[node] ?? -1, source, entry).some(
              other => leading.has(other),
            )
          ) {
            found.add(node)
          }
        }
        portalSets.set(key, found)
      }
      return found
    }
    const enteredBy = (source: number, node: number) =>
      enteredFrom(model, model.subjectOf[node] ?? -1, source, entry).filter(
        other => leading.has(other),
      )
    const localOf = new Map(sorted.map((source, at) => [source, at]))
    const crossingEdges = sorted.map(source => {
      const portals = portalsFor(source)
      const found = new Set<number>()
      for (const node of crossings.byIdentity.get(
        model.identityOf[source] ?? -1,
      ) ?? []) {
        if (portals.has(node)) {
          for (const other of enteredBy(source, node)) {
            found.add(localOf.get(other) ?? -1)
          }
        }
      }
      return [...found]
    })
    const cyclic = new Set<number>()
    await forEachStronglyConnected(crossingEdges, members => {
      const [only] = members
      if (
        members.length > 1 ||
        (only !== undefined && crossingEdges[only]?.includes(only))
      ) {
        for (const at of members) {
          cyclic.add(sorted[at] ?? -1)
        }
      }
    })
    const stateKeys = new Map<string, number>()
    const stateOf = new Map<number, number>()
    const states: { context: number; sources: number[] }[] = []
    for (const source of sorted) {
      const context =
        model.identities[model.identityOf[source] ?? -1]?.context ?? 0
      const key = cyclic.has(source)
        ? `${source}`
        : `${context} ${keyOf(source)}`
      let state = stateKeys.get(key)
      if (state === undefined) {
        state = states.length
        stateKeys.set(key, state)
        states.push({ context, sources: [] })
      }
      states[state]?.sources.push(source)
      stateOf.set(source, state)
    }
    const { size } = model
    const at = (state: number, node: number) => state * size + node
    const entryBase = states.length * size
    const entrySources: number[] = []
    const entriesOf = new Map<number, number[]>()
    const edges = new Map<number, number[]>()
    const nodes: number[] = []
    const hits: number[] = []
    const plainByKey = new Map<string, { plain: Uint8Array; ends: Set<number> }>()
    const cones = states.map(({ context, sources }) => {
      const [first = -1] = sources
      const key = keyOf(first)
      let found = plainByKey.get(key)
      if (!found) {
        const ends = new Set([...targets, ...portalsFor(first)])
        found = { plain: unrewrittenCone(model, ends, work), ends }
        plainByKey.set(key, found)
      }
      const roots: number[] = []
      for (const source of sources) {
        roots.push(...listOf(model.roots, source))
      }
      return walkCone(
        model,
        found.plain,
        found.ends,
        context,
        roots,
        sinks,
        work,
      )
    })
    for (const source of sorted) {
      const state = stateOf.get(source) ?? 0
      const cone = cones[state] ?? NO_CONE
      const entries: number[] = []
      for (const root of listOf(model.roots, source)) {
        if (cone.has(root)) {
          const id = entryBase + entrySources.length
          entrySources.push(source)
          entries.push(id)
          nodes.push(id)
          edges.set(id, [at(state, root)])
        }
      }
      entriesOf.set(source, entries)
    }
    for (const [state, { context, sources }] of states.entries()) {
      const [first] = sources
      if (first === undefined) {
        continue
      }
      const to = model.contexts[context]?.to ?? new Map<number, number>()
      const cone = cones[state] ?? NO_CONE
      const portals = portalsFor(first)
      const seen = new Set<number>()
      const walk: number[] = []
      for (const source of sources) {
        for (const root of listOf(model.roots, source)) {
          if (cone.has(root) && !seen.has(root)) {
            seen.add(root)
            walk.push(root)
          }
        }
      }
      walk.reverse()
      for (let node = walk.pop(); node !== undefined; node = walk.pop()) {
        const here = at(state, node)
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
            out.push(at(state, next))
            if (!seen.has(next)) {
              seen.add(next)
              walk.push(next)
            }
          }
        }
        if (portals.has(node)) {
          for (const other of enteredBy(first, node)) {
            out.push(...(entriesOf.get(other) ?? []))
          }
        }
        edges.set(here, out)
      }
    }
    const graph: GraphSubgraph = {
      source: -1,
      roots: [],
      nodes,
      targets: hits,
      edges,
    }
    const condensed = await condense(graph, work, [...entriesOf.values()].flat(), counted)
    const answers = new Map<number, GraphIntoPaths>()
    for (const into of model.positionsOf(cross.into)) {
      const roots: number[] = []
      for (const source of listOf(model.enter, into)) {
        roots.push(...(entriesOf.get(source) ?? []))
      }
      let count: GraphCount = 0
      for (const root of roots) {
        count = addCounts(
          count,
          condensed.counts.get(condensed.componentOf.get(root) ?? -1) ?? 0,
        )
      }
      if (counted ? !isZero(count) : roots.length) {
        answers.set(into, { into, count, roots })
      }
    }
    return new GraphIntoPathsIndex(
      model,
      graph,
      condensed,
      answers,
      leading.size,
      entryBase,
      entrySources,
      counted,
    )
  }

  /** Every path of the `into`, as segments; refused up front, with the exact count, past the budget. */
  async *paths(
    into: number,
    work: GraphQueryWork,
  ): AsyncGenerator<GraphSegment[]> {
    if (!this.counted) {
      throw new Error('Listing every path needs the counts this index was built without')
    }
    const answer = this.answers.get(into)
    if (!answer) {
      return
    }
    let longest = 0
    for (const root of answer.roots) {
      longest = Math.max(
        longest,
        (this.condensed.longest[
          this.condensed.componentOf.get(root) ?? -1
        ] ?? 1) - 1,
      )
    }
    const bound = listingBound(answer.count, longest)
    if (!work.affords(bound)) {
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
        const last = segments[segments.length - 1]
        if (node >= this.entryBase) {
          const through = last?.nodes[last.nodes.length - 1]
          segments.push({
            into:
              through === undefined
                ? into
                : (this.model.subjectOf[through] ?? -1),
            source: this.entrySources[node - this.entryBase] ?? -1,
            nodes: [],
          })
        } else {
          last?.nodes.push(node % size)
        }
      }
      yield segments
    }
  }
}
