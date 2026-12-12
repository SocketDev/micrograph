import { canonicalJson, compareCodeUnits } from '../util/canonical-json.js'
import { engine } from '../engine/engine.js'
import { GraphRecordError, GraphTextError, engineCall } from './graph-errors.js'
import {
  graphForwardBreak,
  graphListBreak,
  graphNodeBreaks,
  graphReachedWithinBreaks,
} from '../format/core-rules.js'
import { graphEdgeIn } from './graph-spec.js'
import { graphLayout, graphLayoutNodes, graphNodeNamed, graphNodePlace } from './graph-layout.js'
import { parseGraphRecord } from './graph-records.js'
import { RankableEdges, rankInOrder } from '../util/refine-in-order.js'
import { forEachStronglyConnected } from '../util/sharing.js'
import { iJsonBreak } from '../util/i-json.js'
import { shouldYieldEventLoop, yieldEventLoop } from '../util/yield.js'

import type { GraphLayout } from './graph-layout.js'
import type { GraphRecord, GraphUnboundTarget } from './graph-records.js'
import type { GraphNodeAccess, GraphRecordBlock, GraphSpec } from './graph-spec.js'
import type { NativeOverlayPaths, NativeSpec } from '../query/graph-query-native.js'

/** A break, at the record of `block` it names by its index there. */
export type GraphProblem = {
  readonly rule: string
  readonly block?: string
  readonly at?: number
  readonly detail: string
}

// A break at a node, by its position.
type NodeProblem = {
  readonly rule: string
  readonly at?: number
  readonly detail: string
}

export type GraphDocument = {
  readonly layout: GraphLayout
  readonly records: readonly (GraphRecord | undefined)[]
  ofKind(kind: number): readonly number[]
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function fail(rule: string, message: string): never {
  throw new GraphRecordError(rule, message)
}

/** The breaks given by node position, each at its block and index. */
export function graphPlacedProblems(
  layout: GraphLayout,
  problems: readonly NodeProblem[],
): GraphProblem[] {
  return problems.map(({ rule, at, detail }) =>
    at === undefined ? { rule, detail } : { rule, ...graphNodePlace(layout, at), detail },
  )
}

// Edges are compared by refinement, not here.
function labelOf({ kind, form, strings }: GraphRecord): string {
  return canonicalJson([
    kind.name,
    ...strings.map(value => value ?? null),
    form.name,
  ])
}

export function graphRecordAccess(
  records: readonly (GraphRecord | undefined)[],
): GraphNodeAccess {
  const at = (node: number) => {
    const record = records[node]
    if (!record) {
      throw new Error(`No node at ${node}`)
    }
    return record
  }
  return {
    kindOf: node => at(node).kind.index,
    formOf: node => at(node).form,
    targetsOf: (node, slot) => records[node]?.lists[slot] ?? [],
    stringOf: (node, column) => records[node]?.strings[column],
  }
}

export async function refuseGraphText(doc: unknown): Promise<void> {
  const text = await iJsonBreak(doc)
  if (text) {
    throw new GraphTextError(`Document text: ${text}`)
  }
}

/**
 * The spec's rules on the graph records; overlays are the host's. Breaks of
 * a record's members or targets are reported alone, as later rules read
 * edges, and no graph is given with any break. Throws a `GraphTextError` for
 * a document that is not I-JSON or nests past `GRAPH_MAX_DEPTH`.
 */
export async function graphCoreProblems(
  spec: GraphSpec,
  doc: unknown,
): Promise<{
  problems: GraphProblem[]
  graph: GraphDocument | undefined
}> {
  await refuseGraphText(doc)
  const layout = graphLayout(spec, doc)
  if ('rule' in layout) {
    return { problems: [layout], graph: undefined }
  }
  const problems: NodeProblem[] = []
  const placed = (): GraphProblem[] => [
    ...graphPlacedProblems(layout, problems),
    ...unscoped,
  ]
  const failed = () => ({ problems: placed(), graph: undefined })
  const { rules } = spec
  const unscoped: GraphProblem[] = []
  const unscopedBlocks: [GraphRecordBlock, readonly unknown[]][] = [
    [spec.declarations, layout.declarations],
    [spec.chunks, layout.chunks],
    [spec.overlays, layout.overlays],
  ]
  for (const [block, records] of unscopedBlocks) {
    for (const [at, record] of records.entries()) {
      if (!isObject(record)) {
        unscoped.push({
          rule: rules.record,
          block: block.name,
          at,
          detail: `${rules.record}: ${block.name} ${at} is no JSON object`,
        })
      }
    }
  }

  const nodes: (GraphRecord | undefined)[] = []
  for (const { kind, position } of graphLayoutNodes(layout)) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    const unbound: GraphUnboundTarget[] = []
    try {
      const record = parseGraphRecord(layout, kind, position, false, fail, unbound)
      nodes.push(record)
      for (const { slot, to } of unbound) {
        const { name, target } = record.form.slots[slot] ?? { name: '', target: '' }
        problems.push({
          rule: rules.target,
          at: position,
          detail: `${name} names no ${target} at ${to}`,
        })
      }
    } catch (error) {
      if (!(error instanceof GraphRecordError)) {
        throw error
      }
      nodes.push(undefined)
      problems.push({ rule: error.rule, at: position, detail: error.message })
    }
  }
  const access = graphRecordAccess(nodes)
  const stopping = new Set([rules.target, rules.member, rules.form])
  if (problems.some(problem => stopping.has(problem.rule))) {
    return failed()
  }
  const present = nodes.flatMap((node, at) => (node ? [{ node, at }] : []))

  for (const { node, at } of present) {
    for (const broken of graphNodeBreaks(spec, access, at)) {
      problems.push({ ...broken, at })
    }
    const unordered = graphListBreak(spec, access, at)
    if (unordered) {
      problems.push({ ...unordered, at })
    }
    const record = layout.nodes[at]
    for (const { name, key } of node.form.slots) {
      const value = isObject(record) ? record[key] : undefined
      if (Array.isArray(value) && value.length === 0) {
        problems.push({
          rule: spec.rules.emptyList,
          at,
          detail: `${name} is empty`,
        })
      }
    }
  }

  const ofKind = (kind: number) =>
    present.flatMap(({ node, at }) => (node.kind.index === kind ? [at] : []))
  const within = spec.reachedWithin
  if (within) {
    const kind = spec.kinds[within.kind]
    const form = kind?.forms[within.form]
    const target = form?.slots[within.target]?.target
    for (const { workspace, member } of await graphReachedWithinBreaks(
      within,
      access,
      nodes.length,
      ofKind(within.kind),
      ofKind(within.scope),
    )) {
      problems.push({
        rule: within.rule,
        at: workspace,
        detail: `a ${form?.name} ${kind?.name} names ${graphNodeNamed(layout, member)} of no ${target} here`,
      })
    }
  }

  const acyclic: number[][] = []
  const all: number[][] = []
  const cycleEdges: (readonly number[])[] = []
  for (const [at, node] of nodes.entries()) {
    const kept: number[] = []
    const every: number[] = []
    const within: number[] = []
    if (node) {
      const kind = node.kind.index
      const form = node.form.index
      for (const slot of node.form.slots.keys()) {
        const cyclic = graphEdgeIn(spec.cycles, kind, form, slot) !== undefined
        const inCycle =
          graphEdgeIn(spec.references, kind, form, slot)?.withinCycle === true
        for (const to of access.targetsOf(at, slot)) {
          every.push(to)
          if (!cyclic) {
            kept.push(to)
          }
          if (inCycle) {
            within.push(to)
          }
        }
      }
    }
    acyclic.push(kept)
    all.push(every)
    cycleEdges.push(within)
  }
  await forEachStronglyConnected(acyclic, members => {
    const [first] = members
    if (
      first !== undefined &&
      (members.length > 1 || acyclic[first]?.includes(first))
    ) {
      problems.push({
        rule: spec.cycles.rule,
        at: first,
        detail: `a cycle of ${members.length} records passes through none of the edges a cycle may pass through`,
      })
    }
  })

  const component = new Int32Array(nodes.length).fill(-1)
  let components = 0
  await forEachStronglyConnected(cycleEdges, members => {
    for (const member of members) {
      component[member] = components
    }
    components++
  })
  for (const { at } of present) {
    const later = graphForwardBreak(
      spec,
      access,
      at,
      (from, to) => component[from] === component[to],
      position => graphNodeNamed(layout, position),
    )
    if (later) {
      problems.push({ ...later, at })
    }
  }

  const reached = new Uint8Array(nodes.length)
  const pending = present.flatMap(({ node, at }) =>
    node.kind.index === spec.roots ? [at] : [],
  )
  for (let at = pending.pop(); at !== undefined; at = pending.pop()) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    if (reached[at]) {
      continue
    }
    reached[at] = 1
    for (const to of all[at] ?? []) {
      pending.push(to)
    }
  }
  const root = spec.kinds[spec.roots]?.name
  for (const { at } of present) {
    if (!reached[at]) {
      problems.push({
        rule: spec.rules.reachable,
        at,
        detail: `not reachable from a ${root}`,
      })
    }
  }

  const indexOf = new Int32Array(nodes.length).fill(-1)
  for (const [index, { at }] of present.entries()) {
    indexOf[at] = index
  }
  const edges = new RankableEdges()
  for (const { node, at } of present) {
    for (const [slot, { arity }] of node.form.slots.entries()) {
      for (const to of access.targetsOf(at, slot)) {
        edges.target(indexOf[to] ?? -1)
      }
      edges.endList(arity !== 'set')
    }
    edges.endNode()
  }
  const labels = present.map(({ node }) => labelOf(node))
  const classes = await rankInOrder({
    size: present.length,
    ...edges.arrays(),
    compareFirst: (a, b) => compareCodeUnits(labels[a] ?? '', labels[b] ?? ''),
  })
  const firstOfClass = new Map<number, number>()
  for (const [index, id] of classes.entries()) {
    const at = present[index]?.at ?? -1
    const first = firstOfClass.get(id)
    if (first === undefined) {
      firstOfClass.set(id, at)
      continue
    }
    problems.push({
      rule: spec.rules.shared,
      at,
      detail: `equal to ${graphNodeNamed(layout, first)}`,
    })
  }
  return problems.length || unscoped.length
    ? failed()
    : { problems: [], graph: { layout, records: nodes, ofKind } }
}

const nativeSpecs = new WeakMap<GraphSpec, NativeSpec>()

/** @internal */
export function nativeSpec(spec: GraphSpec): NativeSpec {
  let found = nativeSpecs.get(spec)
  if (!found) {
    found = new (engine().NativeSpec)(spec.source)
    nativeSpecs.set(spec, found)
  }
  return found
}

/**
 * The spec's extensions on a document whose own rules hold, run by the
 * engine, given the paths of the overlays they read.
 */
export async function graphExtensionProblems(
  spec: GraphSpec,
  doc: unknown,
  overlays: readonly NativeOverlayPaths[] = [],
): Promise<GraphProblem[]> {
  if (!spec.extensions.length) {
    return []
  }
  const { extensionProblemsOf } = engine()
  const native = nativeSpec(spec)
  const text = new TextEncoder().encode(JSON.stringify(doc))
  const problems = await engineCall(() => extensionProblemsOf(native, text, [...overlays]))
  const rules = new Set(spec.extensions.map(({ rule }) => rule))
  return problems.map(({ rule, block, at, detail }) => {
    if (!rules.has(rule)) {
      throw new Error(`The engine breaks ${rule} on a document whose own rules hold`)
    }
    return {
      rule,
      ...(block === undefined ? {} : { block }),
      ...(at === undefined ? {} : { at }),
      detail,
    }
  })
}

/** A spec's own rules and extensions, for a spec with no overlays. */
export async function validateGraph(spec: GraphSpec, doc: unknown): Promise<GraphProblem[]> {
  const { problems, graph } = await graphCoreProblems(spec, doc)
  return graph ? graphExtensionProblems(spec, doc) : problems
}
