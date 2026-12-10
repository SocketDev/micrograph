import { canonicalJson, compareCodeUnits } from '../util/canonical-json.js'
import {
  RICH_SBOM_NODE_RULES,
  breaksW10,
  breaksW3d,
  breaksW4,
  classifyRichSBOMRecords,
  richSBOMHeaderBreak,
  richSBOMW3bBreaks,
} from './core-rules.js'
import {
  RICH_SBOM_IDENTITY_FIELDS,
  isObject,
  richSBOMSlot,
} from './document.js'
import {
  RichSBOMOverlayError,
  documentSubjectGraph,
  registeredRichSBOMOverlays,
  richSBOMOverlayRecords,
  richSBOMOverlayValueCheck,
  richSBOMOverlayValues,
} from '../overlay/overlay.js'
import {
  defineRichSBOMRegistry,
  isRichSBOMBodySpec,
  isRichSBOMOverlayName,
} from '../overlay/overlay-registry.js'
import { richSBOMW13Breaks } from '../lockfile/lockfile-form.js'
import { RankableEdges, rankInOrder } from '../util/refine-in-order.js'
import { forEachStronglyConnected } from '../util/sharing.js'
import {
  RichSBOMRecordError,
  richSBOMInputAccess,
  richSBOMInputSlots,
  richSBOMNodeOf,
} from '../store/store.js'
import { shouldYieldEventLoop, yieldEventLoop } from '../util/yield.js'

import type { RichSBOMKind } from './document.js'
import type { RichSBOMLockfileSubject } from '../lockfile/lockfile-form.js'
import type { RichSBOMRegistry } from '../overlay/overlay-registry.js'
import type { RichSBOMNodeInput } from '../store/store.js'

const DEPENDS_ON = richSBOMSlot('dependency', 'dependsOn')

export type RichSBOMRule =
  | 'W0'
  | 'W1'
  | 'W2'
  | 'W3'
  | 'W3b'
  | 'W3c'
  | 'W3d'
  | 'W4'
  | 'W5'
  | 'W6'
  | 'W7'
  | 'W8'
  | 'W10'
  | 'W11'
  | 'W12'
  | 'W13'
  | 'W14'
  | 'E3'
  | 'E5'
  | 'O1'
  | 'O2'
  | 'O3'
  | 'O4'

export type RichSBOMProblem = {
  rule: RichSBOMRule
  at?: number
  detail: string
}

type Node = RichSBOMNodeInput<string>

// Edges are compared by refinement, not here.
function labelOf(node: Node): string {
  const fields: { readonly [name: string]: unknown } = node
  const label = [
    node.kind,
    ...RICH_SBOM_IDENTITY_FIELDS[node.kind].map(name => fields[name] ?? null),
  ]
  if (node.kind === 'dependency') {
    label.push(
      'member' in node ? 'member' : node.unresolved ? 'unresolved' : 'package',
    )
  }
  return canonicalJson(label)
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

  const { outOfBlock } = classifyRichSBOMRecords(doc)
  for (const { at, detail } of outOfBlock) {
    problems.push({ rule: 'W11', at, detail })
  }
  const nodes: (Node | undefined)[] = []
  for (const [at, record] of doc.entries()) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    if (at > 0 && isObject(record) && record['type'] === 'header') {
      problems.push({ rule: 'W0', at, detail: 'a second header' })
    }
    try {
      nodes.push(richSBOMNodeOf(record, at))
    } catch (error) {
      if (!(error instanceof RichSBOMRecordError)) {
        throw error
      }
      nodes.push(undefined)
      problems.push({ rule: error.rule, at, detail: error.message })
    }
  }
  const { access, lists } = richSBOMInputAccess(nodes)

  for (const [at, node] of nodes.entries()) {
    const slots = node ? richSBOMInputSlots(node) : []
    for (const [slot, { name, target }] of slots.entries()) {
      for (const to of access.targetsOf(at, slot)) {
        if (nodes[to]?.kind !== target) {
          problems.push({
            rule: 'W1',
            at,
            detail: `${name} names no ${target} at ${to}`,
          })
        }
      }
    }
  }
  if (problems.some(({ rule }) => rule === 'W1' || rule === 'W2')) {
    return problems
  }
  const present = nodes.flatMap((node, at) => (node ? [{ node, at }] : []))

  for (const { node, at } of present) {
    for (const rule of RICH_SBOM_NODE_RULES[node.kind]) {
      const broken = rule(access, at)
      if (broken) {
        problems.push({ ...broken, at })
      }
    }
    const named = node.kind === 'member' ? breaksW3d(access, at) : undefined
    if (named) {
      problems.push({ ...named, at })
    }
    const unordered = breaksW4(access, at)
    if (unordered) {
      problems.push({ ...unordered, at })
    }
    const record = doc[at]
    for (const { name } of richSBOMInputSlots(node)) {
      const value = isObject(record) ? record[name] : undefined
      if (Array.isArray(value) && value.length === 0) {
        problems.push({ rule: 'W5', at, detail: `${name} is empty` })
      }
    }
  }

  const ofKind = (kind: RichSBOMKind) =>
    present.flatMap(({ node, at }) => (node.kind === kind ? [at] : []))
  for (const { workspace, member } of await richSBOMW3bBreaks(
    access,
    nodes.length,
    ofKind('dependency'),
    ofKind('workspace'),
  )) {
    problems.push({
      rule: 'W3b',
      at: workspace,
      detail: `a module dependency names member ${member} of no member here`,
    })
  }

  const acyclic: number[][] = []
  const all: number[][] = []
  const dependsOn: (readonly number[])[] = []
  for (const [at, node] of nodes.entries()) {
    const through: number[] = []
    const every: number[] = []
    const slots = node ? richSBOMInputSlots(node) : []
    for (const [slot, { name }] of slots.entries()) {
      // W6: the edges a cycle may pass through.
      const cyclic = name === 'dependsOn' || name === 'member'
      for (const to of access.targetsOf(at, slot)) {
        every.push(to)
        if (!cyclic) {
          through.push(to)
        }
      }
    }
    acyclic.push(through)
    all.push(every)
    dependsOn.push(
      node?.kind === 'dependency' ? (lists[at]?.[DEPENDS_ON] ?? []) : [],
    )
  }
  await forEachStronglyConnected(acyclic, members => {
    const [first] = members
    if (
      first !== undefined &&
      (members.length > 1 || acyclic[first]?.includes(first))
    ) {
      problems.push({
        rule: 'W6',
        at: first,
        detail: `a cycle of ${members.length} records passes through neither dependsOn nor a member edge`,
      })
    }
  })

  const component = new Int32Array(nodes.length).fill(-1)
  let components = 0
  await forEachStronglyConnected(dependsOn, members => {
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
    node.kind === 'producer' ? [at] : [],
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
      problems.push({ rule: 'W7', at, detail: 'not reachable from a producer' })
    }
  }

  const indexOf = new Int32Array(nodes.length).fill(-1)
  for (const [index, { at }] of present.entries()) {
    indexOf[at] = index
  }
  const edges = new RankableEdges()
  for (const { node, at } of present) {
    for (const [slot, { arity }] of richSBOMInputSlots(node).entries()) {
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
    problems.push({ rule: 'W8', at, detail: `equal to record ${first}` })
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
  const declarations = known.findIndex(({ name }) => name === 'declarations')
  const declared = scopedRecords.has('declarations') ? walked[declarations] : []
  let declaredBy: Map<string, number[]> | undefined
  if (
    isRichSBOMOverlayName(registry, 'declarations') &&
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
    const target =
      node?.kind !== 'dependency'
        ? undefined
        : 'member' in node
          ? nodes[node.member]
          : nodes[node.package]
    if (target?.kind === 'member') {
      return { member: target.key }
    }
    if (target?.kind === 'package') {
      return node?.kind === 'dependency' && node.unresolved
        ? { package: target.id, unresolved: true }
        : { package: target.id }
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
    ofKind('dependency'),
    ofKind('workspace'),
  )) {
    problems.push({ rule: 'W13', at: workspace, detail })
  }
  return problems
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
