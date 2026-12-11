import { canonicalJson, compareCodeUnits } from '../util/canonical-json.js'
import {
  classifyGraphRecords,
  graphForwardBreak,
  graphHeaderBreak,
  graphListBreak,
  graphNodeBreaks,
  graphReachedWithinBreaks,
} from '../format/core-rules.js'
import { bindGraphExtensions } from './graph-extensions.js'
import { graphEdgeIn } from './graph-spec.js'
import { parseGraphRecord } from './graph-records.js'
import { RankableEdges, rankInOrder } from '../util/refine-in-order.js'
import { forEachStronglyConnected } from '../util/sharing.js'
import { iJsonBreak } from '../util/i-json.js'
import { shouldYieldEventLoop, yieldEventLoop } from '../util/yield.js'

import type {
  GraphBoundExtension,
  GraphExtension,
  GraphExtensionInput,
} from './graph-extensions.js'
import type { GraphRecord } from './graph-records.js'
import type { GraphNodeAccess, GraphSpec } from './graph-spec.js'

export type GraphProblem = {
  readonly rule: string
  readonly at?: number
  readonly detail: string
}

export class GraphRecordError extends Error {
  constructor(
    readonly rule: string,
    message: string,
  ) {
    super(message)
  }
}

/** A document's text that is not I-JSON (RFC 7493). */
export class GraphTextError extends Error {}

export type GraphDocument = {
  readonly records: readonly (GraphRecord | undefined)[]
  readonly access: GraphNodeAccess
  ofKind(kind: number): readonly number[]
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function fail(rule: string, message: string): never {
  throw new GraphRecordError(rule, message)
}

export function graphRecordOf(
  spec: GraphSpec,
  record: unknown,
  at: number,
): GraphRecord | undefined {
  return parseGraphRecord(spec, record, at, false, fail)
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

/** Throws a `GraphTextError` for a document that is not I-JSON. */
export function refuseGraphText(doc: readonly unknown[]): void {
  const text = iJsonBreak(doc)
  if (text) {
    throw new GraphTextError(`Document text: ${text}`)
  }
}

/**
 * The spec's rules on the graph records; overlays are the host's. Breaks of
 * a record's members or targets are reported alone, as later rules read
 * edges, and no graph is given with any break. Throws a `GraphTextError` for
 * a document that is not I-JSON.
 */
export async function graphCoreProblems(
  spec: GraphSpec,
  doc: readonly unknown[],
): Promise<{
  problems: GraphProblem[]
  graph: GraphDocument | undefined
}> {
  refuseGraphText(doc)
  const problems: GraphProblem[] = []
  const header = graphHeaderBreak(spec, doc)
  if (header) {
    return { problems: [{ ...header, at: 0 }], graph: undefined }
  }
  const failed = () => ({ problems, graph: undefined })

  const { codes, outOfBlock } = classifyGraphRecords(doc, spec)
  for (const { at, detail } of outOfBlock) {
    problems.push({ rule: spec.rules.blocks, at, detail })
  }
  const nodes: (GraphRecord | undefined)[] = []
  for (const [at, record] of doc.entries()) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    if (
      at > 0 &&
      isObject(record) &&
      record[spec.typeMember] === spec.headerType
    ) {
      problems.push({ rule: spec.rules.header, at, detail: 'a second header' })
    }
    try {
      nodes.push(graphRecordOf(spec, record, at))
    } catch (error) {
      if (!(error instanceof GraphRecordError)) {
        throw error
      }
      nodes.push(undefined)
      problems.push({ rule: error.rule, at, detail: error.message })
    }
  }
  const access = graphRecordAccess(nodes)

  // A target's kind is its type, so a record its form refuses still has one.
  for (const [at, node] of nodes.entries()) {
    for (const [slot, { name, target, targetKind }] of (
      node?.form.slots ?? []
    ).entries()) {
      for (const to of access.targetsOf(at, slot)) {
        if (codes[to] !== targetKind) {
          problems.push({
            rule: spec.rules.target,
            at,
            detail: `${name} names no ${target} at ${to}`,
          })
        }
      }
    }
  }
  const stopping = new Set([
    spec.rules.target,
    spec.rules.member,
    spec.rules.form,
  ])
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
    const record = doc[at]
    for (const { name } of node.form.slots) {
      const value = isObject(record) ? record[name] : undefined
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
        detail: `a ${form?.name} ${kind?.name} names ${target} ${member} of no ${target} here`,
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
      detail: `equal to record ${first}`,
    })
  }
  return problems.length
    ? failed()
    : { problems, graph: { records: nodes, access, ofKind } }
}

export async function graphExtensionProblems(
  extensions: readonly GraphBoundExtension[],
  graph: GraphDocument,
  overlayPaths: GraphExtensionInput['overlayPaths'],
): Promise<GraphProblem[]> {
  const input: GraphExtensionInput = {
    nodes: graph.access,
    size: graph.records.length,
    ofKind: graph.ofKind,
    overlayPaths,
  }
  const problems: GraphProblem[] = []
  for (const { rule, check } of extensions) {
    for (const { at, detail } of await check(input)) {
      problems.push({ rule, at, detail })
    }
  }
  return problems
}

/** A spec's own rules and extensions, for a spec with no overlays. */
export async function validateGraph(
  spec: GraphSpec,
  doc: readonly unknown[],
  extensions: readonly GraphExtension[] = [],
): Promise<GraphProblem[]> {
  const bound = bindGraphExtensions(spec, extensions)
  const { problems, graph } = await graphCoreProblems(spec, doc)
  return graph
    ? graphExtensionProblems(bound, graph, () => undefined)
    : problems
}
