import { canonicalJson, compareCodeUnits } from './canonical-json.js'
import {
  breaksW10,
  breaksW4,
  classifyGraphRecords,
  richSBOMHeaderBreak,
  richSBOMNodeBreaks,
  richSBOMW3bBreaks,
} from './core-rules.js'
import { RICH_SBOM_SPEC, isObject } from './document.js'
import {
  RichSBOMOverlayError,
  documentSubjectGraph,
  registeredRichSBOMOverlays,
  richSBOMOverlayRecords,
  richSBOMOverlayValueCheck,
  richSBOMOverlayValues,
} from './overlay.js'
import {
  defineRichSBOMRegistry,
  isRichSBOMBodySpec,
  isRichSBOMOverlayName,
} from './overlay-registry.js'
import { richSBOMW13Breaks } from './lockfile-form.js'
import { RankableEdges, rankInOrder } from './refine-in-order.js'
import { forEachStronglyConnected } from './sharing.js'
import { RichSBOMRecordError, richSBOMRecordOf } from './store.js'
import { shouldYieldEventLoop, yieldEventLoop } from './yield.js'

import type { GraphNodeAccess } from './graph-spec.js'
import type { GraphRecord } from './graph-records.js'
import type { RichSBOMLockfileSubject } from './lockfile-form.js'
import type { RichSBOMRegistry } from './overlay-registry.js'

const SPEC = RICH_SBOM_SPEC

const RICH_SBOM_RULES = [
  'W0',
  'W1',
  'W2',
  'W3',
  'W3b',
  'W3c',
  'W3d',
  'W4',
  'W5',
  'W6',
  'W7',
  'W8',
  'W10',
  'W11',
  'W12',
  'W13',
  'W14',
  'E3',
  'E5',
  'O1',
  'O2',
  'O3',
  'O4',
] as const

export type RichSBOMRule = (typeof RICH_SBOM_RULES)[number]

export type RichSBOMProblem = {
  rule: RichSBOMRule
  at?: number
  detail: string
}

// Edges are compared by refinement, not here.
function labelOf({ kind, form, strings }: GraphRecord): string {
  return canonicalJson([
    kind.name,
    ...strings.map(value => value ?? null),
    form.name,
  ])
}

function recordAccess(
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

export type RichSBOMValidateOptions = {
  // W13 costs the size of every group's tree, which an untrusted document can
  // make far larger than itself.
  readonly lockfileForm?: boolean
}

/**
 * Breaks of W1 or W2 are reported alone, as later rules read edges; overlays
 * are checked once the core breaks none.
 */
export async function validateRichSBOM<Values>(
  doc: readonly unknown[],
  registry: RichSBOMRegistry<Values>,
  { lockfileForm = true }: RichSBOMValidateOptions = {},
): Promise<RichSBOMProblem[]> {
  defineRichSBOMRegistry(registry)
  const problems: RichSBOMProblem[] = []
  const header = richSBOMHeaderBreak(doc)
  if (header) {
    return [{ ...header, at: 0 }]
  }

  const { outOfBlock } = classifyGraphRecords(doc)
  for (const { at, detail } of outOfBlock) {
    problems.push({ rule: rule(SPEC.rules.blocks), at, detail })
  }
  const nodes: (GraphRecord | undefined)[] = []
  for (const [at, record] of doc.entries()) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    if (
      at > 0 &&
      isObject(record) &&
      record[SPEC.typeMember] === SPEC.headerType
    ) {
      problems.push({
        rule: rule(SPEC.rules.header),
        at,
        detail: 'a second header',
      })
    }
    try {
      nodes.push(richSBOMRecordOf(record, at))
    } catch (error) {
      if (!(error instanceof RichSBOMRecordError)) {
        throw error
      }
      nodes.push(undefined)
      problems.push({ rule: error.rule, at, detail: error.message })
    }
  }
  const access = recordAccess(nodes)

  for (const [at, node] of nodes.entries()) {
    for (const [slot, { name, target, targetKind }] of (
      node?.form.slots ?? []
    ).entries()) {
      for (const to of access.targetsOf(at, slot)) {
        if (nodes[to]?.kind.index !== targetKind) {
          problems.push({
            rule: rule(SPEC.rules.target),
            at,
            detail: `${name} names no ${target} at ${to}`,
          })
        }
      }
    }
  }
  const stopping = new Set([SPEC.rules.target, SPEC.rules.form])
  if (problems.some(problem => stopping.has(problem.rule))) {
    return problems
  }
  const present = nodes.flatMap((node, at) => (node ? [{ node, at }] : []))

  for (const { node, at } of present) {
    for (const broken of richSBOMNodeBreaks(access, at)) {
      problems.push({ ...broken, at })
    }
    const unordered = breaksW4(access, at)
    if (unordered) {
      problems.push({ ...unordered, at })
    }
    const record = doc[at]
    for (const { name } of node.form.slots) {
      const value = isObject(record) ? record[name] : undefined
      if (Array.isArray(value) && value.length === 0) {
        problems.push({
          rule: rule(SPEC.rules.emptyList),
          at,
          detail: `${name} is empty`,
        })
      }
    }
  }

  const ofKind = (kind: number) =>
    present.flatMap(({ node, at }) => (node.kind.index === kind ? [at] : []))
  const within = SPEC.reachedWithin
  for (const { workspace, member } of await richSBOMW3bBreaks(
    access,
    nodes.length,
    ofKind(within.kind),
    ofKind(within.scope),
  )) {
    problems.push({
      rule: rule(within.rule),
      at: workspace,
      detail: `a module dependency names member ${member} of no member here`,
    })
  }

  const through = (record: GraphRecord, slot: number) =>
    SPEC.cycles.edges.some(
      edge =>
        edge.kind === record.kind.index &&
        edge.slot === slot &&
        (edge.form === undefined || edge.form === record.form.index),
    )
  const inCycle = SPEC.references.edges.find(edge => edge.withinCycle)
  const acyclic: number[][] = []
  const all: number[][] = []
  const cycleEdges: (readonly number[])[] = []
  for (const [at, node] of nodes.entries()) {
    const kept: number[] = []
    const every: number[] = []
    for (const slot of (node?.form.slots ?? []).keys()) {
      const cyclic = node !== undefined && through(node, slot)
      for (const to of access.targetsOf(at, slot)) {
        every.push(to)
        if (!cyclic) {
          kept.push(to)
        }
      }
    }
    acyclic.push(kept)
    all.push(every)
    cycleEdges.push(
      node && inCycle && node.kind.index === inCycle.kind
        ? (node.lists[inCycle.slot] ?? [])
        : [],
    )
  }
  await forEachStronglyConnected(acyclic, members => {
    const [first] = members
    if (
      first !== undefined &&
      (members.length > 1 || acyclic[first]?.includes(first))
    ) {
      problems.push({
        rule: rule(SPEC.cycles.rule),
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
    const later = breaksW10(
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
    node.kind.index === SPEC.roots ? [at] : [],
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
  for (const { at } of present) {
    if (!reached[at]) {
      problems.push({
        rule: rule(SPEC.rules.reachable),
        at,
        detail: 'not reachable from a producer',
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
      rule: rule(SPEC.rules.shared),
      at,
      detail: `equal to record ${first}`,
    })
  }
  if (problems.length) {
    return problems
  }

  let overlays: ReturnType<typeof richSBOMOverlayRecords>
  try {
    overlays = richSBOMOverlayRecords(doc)
  } catch (error) {
    if (
      !(error instanceof RichSBOMOverlayError) &&
      !(error instanceof RichSBOMRecordError)
    ) {
      throw error
    }
    return [{ rule: error.rule, detail: error.message }]
  }
  const { scoped: scopedRecords, bodies } = overlays
  const bodyAt = new Map<string, number>()
  for (const [at, { name, value }] of bodies) {
    const text = jsonText(value)
    if (text === undefined) {
      problems.push({
        rule: 'O3',
        at,
        detail: `overlay ${name} has a body with no JSON value`,
      })
      continue
    }
    const key = `${name}|${text}`
    const first = bodyAt.get(key)
    if (first !== undefined) {
      problems.push({
        rule: 'W8',
        at,
        detail: `a body equal to record ${first}`,
      })
    }
    bodyAt.set(key, at)
    if (!isRichSBOMOverlayName(registry, name)) {
      continue
    }
    const spec = registry[name]
    if (!isRichSBOMBodySpec(spec)) {
      problems.push({
        rule: 'O1',
        at,
        detail: `overlay ${name} has a body, not a scope`,
      })
    } else if (!spec.isValue(value)) {
      problems.push({
        rule: 'O3',
        at,
        detail: `overlay ${name} holds a body its spec refuses`,
      })
    }
  }

  const registered = registeredRichSBOMOverlays(registry, scopedRecords)
  const known = registered.flatMap(overlay =>
    overlay instanceof RichSBOMOverlayError ? [] : [overlay],
  )
  const walked = await richSBOMOverlayValues(
    documentSubjectGraph(doc, nodes),
    known,
  )
  for (const overlay of registered) {
    if (overlay instanceof RichSBOMOverlayError) {
      problems.push({ rule: overlay.rule, detail: overlay.message })
      continue
    }
    const values = walked[known.indexOf(overlay)]
    if (values === undefined) {
      throw new Error(`Overlay ${overlay.name} was not walked`)
    }
    if (values instanceof RichSBOMOverlayError) {
      problems.push({ rule: values.rule, detail: values.message })
      continue
    }
    const check = richSBOMOverlayValueCheck(overlay, bodies)
    for (const { path, value } of values) {
      const refused = check(value)
      if (refused instanceof RichSBOMOverlayError) {
        problems.push({
          rule: refused.rule,
          detail: `${refused.message}, at [${path.join(',')}]`,
        })
      }
    }
  }

  if (!lockfileForm) {
    return problems
  }
  const builtin = lockfileFormBuiltin()
  const declarations = known.findIndex(
    ({ name }) => name === builtin.declarations,
  )
  const declared = scopedRecords.has(builtin.declarations)
    ? walked[declarations]
    : []
  let declaredBy: Map<string, number[]> | undefined
  if (
    isRichSBOMOverlayName(registry, builtin.declarations) &&
    Array.isArray(declared)
  ) {
    declaredBy = new Map()
    for (const { path } of declared) {
      const [, workspace, member, dependency] = path
      const key = `${workspace} ${member}`
      const list = declaredBy.get(key) ?? []
      list.push(dependency ?? -1)
      declaredBy.set(key, list)
    }
  }
  const subjectOf = (dependency: number): RichSBOMLockfileSubject => {
    const node = nodes[dependency]
    const via = node?.kind.index === builtin.dependency ? builtin.via : -1
    const target = nodes[node?.lists[via]?.[0] ?? -1]
    const [string] = target?.strings ?? []
    if (target?.kind.index === builtin.member && string !== undefined) {
      return { member: string }
    }
    if (target?.kind.index === builtin.package && string !== undefined) {
      const flag = node?.kind.flagNames.indexOf(builtin.flag) ?? -1
      return node?.form.flags[flag]
        ? { package: string, unresolved: true }
        : { package: string }
    }
    throw new Error(`Record ${dependency} is no dependency`)
  }
  for (const { workspace, detail } of await richSBOMW13Breaks(
    {
      nodes: access,
      subjectOf,
      declaredBy:
        declaredBy &&
        ((workspace, member) =>
          declaredBy?.get(`${workspace} ${member}`) ?? []),
    },
    ofKind(builtin.dependency),
    ofKind(builtin.scope),
  )) {
    problems.push({ rule: rule(builtin.rule), at: workspace, detail })
  }
  return problems
}

function lockfileFormBuiltin() {
  const params = SPEC.builtins.get('lockfileForm')
  const text = (name: string) => {
    const value = params?.[name]
    if (typeof value !== 'string') {
      throw new Error(`The lockfileForm builtin has no ${name}`)
    }
    return value
  }
  const kind = (name: string) => {
    const index = SPEC.kindIndex.get(text(name))
    if (index === undefined) {
      throw new Error(`The lockfileForm builtin names no kind ${name}`)
    }
    return index
  }
  const dependency = kind('dependency')
  const via = SPEC.kinds[dependency]?.roles.indexOf(text('via')) ?? -1
  return {
    rule: text('rule'),
    declarations: text('declarations'),
    scope: kind('scope'),
    dependency,
    via,
    flag: text('flag'),
    package: kind('package'),
    member: kind('member'),
  }
}

function rule(name: string): RichSBOMRule {
  const known = RICH_SBOM_RULES.find(rule => rule === name)
  if (known === undefined) {
    throw new Error(`The spec names a rule ${name} the types do not`)
  }
  return known
}

function jsonText(value: unknown): string | undefined {
  if (value === undefined) {
    return undefined
  }
  try {
    return canonicalJson(value)
  } catch {
    return undefined
  }
}
