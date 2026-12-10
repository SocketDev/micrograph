import { sortedUniq } from '../util/arrays.js'
import { RICH_SBOM_KINDS, RICH_SBOM_SPEC, isObject } from './document.js'
import { forEachStronglyConnected } from '../util/sharing.js'
import { shouldYieldEventLoop, yieldEventLoop } from '../util/yield.js'

import type { RichSBOMKind } from './document.js'
import type {
  GraphBreak,
  GraphNodeAccess,
  GraphPathTrie,
  GraphReachedWithin,
  GraphSpec,
  GraphTargets,
} from '../graph/graph-spec.js'

const SPEC = RICH_SBOM_SPEC

const BREAK_RULES = [
  'E5',
  'W0',
  'W3',
  'W3c',
  'W3d',
  'W4',
  'W10',
  'W11',
  'W12',
  'W14',
] as const

export type RichSBOMBreak = {
  rule: (typeof BREAK_RULES)[number]
  detail: string
}

export function richSBOMBreak({ rule, detail }: GraphBreak): RichSBOMBreak {
  const known = BREAK_RULES.find(name => name === rule)
  if (known === undefined) {
    throw new Error(`The spec names a rule ${rule} the types do not`)
  }
  return { rule: known, detail }
}

export type RichSBOMTargets = GraphTargets

export type RichSBOMNodeAccess = GraphNodeAccess

export function richSBOMNodeBreak(
  nodes: GraphNodeAccess,
  node: number,
  spec: GraphSpec = SPEC,
): RichSBOMBreak | undefined {
  const broken = graphNodeBreak(spec, nodes, node, true)
  return broken && richSBOMBreak(broken)
}

// The builder trusts its host for these (§4).
export function richSBOMLoaderBreak(
  nodes: GraphNodeAccess,
  node: number,
  spec: GraphSpec = SPEC,
): RichSBOMBreak | undefined {
  const broken = graphNodeBreak(spec, nodes, node, false)
  return broken && richSBOMBreak(broken)
}

/** The first break of the node rules a builder checks, or of the rest. */
export function graphNodeBreak(
  spec: GraphSpec,
  nodes: GraphNodeAccess,
  node: number,
  builder: boolean,
): GraphBreak | undefined {
  for (const rule of spec.nodeRules[nodes.kindOf(node)] ?? []) {
    if (rule.builder === builder) {
      const broken = rule.check(nodes, node)
      if (broken) {
        return broken
      }
    }
  }
  return undefined
}

export function graphNodeBreaks(
  spec: GraphSpec,
  nodes: GraphNodeAccess,
  node: number,
): GraphBreak[] {
  const breaks: GraphBreak[] = []
  for (const rule of spec.nodeRules[nodes.kindOf(node)] ?? []) {
    const broken = rule.check(nodes, node)
    if (broken) {
      breaks.push(broken)
    }
  }
  return breaks
}

export function richSBOMNodeBreaks(
  nodes: GraphNodeAccess,
  node: number,
): RichSBOMBreak[] {
  return graphNodeBreaks(SPEC, nodes, node).map(richSBOMBreak)
}

export function breaksW4(
  nodes: GraphNodeAccess,
  node: number,
): RichSBOMBreak | undefined {
  const broken = graphListBreak(SPEC, nodes, node)
  return broken && richSBOMBreak(broken)
}

export function graphListBreak(
  spec: GraphSpec,
  nodes: GraphNodeAccess,
  node: number,
): GraphBreak | undefined {
  const rule = spec.rules.lists
  for (const [slot, { name, arity }] of nodes.formOf(node).slots.entries()) {
    const targets = nodes.targetsOf(node, slot)
    if (arity === 'set') {
      for (let at = 1; at < targets.length; at++) {
        if ((targets[at - 1] ?? 0) >= (targets[at] ?? 0)) {
          return { rule, detail: `${name} is not ascending without repeats` }
        }
      }
    } else if (targets.length > 1 && new Set(targets).size < targets.length) {
      return { rule, detail: `${name} repeats an entry` }
    }
  }
  return undefined
}

export function breaksW10(
  nodes: GraphNodeAccess,
  node: number,
  inOneCycle: (from: number, to: number) => boolean,
): RichSBOMBreak | undefined {
  const broken = graphForwardBreak(SPEC, nodes, node, inOneCycle)
  return broken && richSBOMBreak(broken)
}

export function graphForwardBreak(
  spec: GraphSpec,
  nodes: GraphNodeAccess,
  node: number,
  inOneCycle: (from: number, to: number) => boolean,
): GraphBreak | undefined {
  const kind = nodes.kindOf(node)
  const form = nodes.formOf(node)
  for (const [slot, { name }] of form.slots.entries()) {
    const forward = spec.references.edges.find(
      edge =>
        edge.kind === kind &&
        edge.slot === slot &&
        (edge.form === undefined || edge.form === form.index),
    )
    if (forward && !forward.withinCycle) {
      continue
    }
    for (const to of nodes.targetsOf(node, slot)) {
      if (to >= node && !(forward && inOneCycle(node, to))) {
        return {
          rule: spec.references.rule,
          detail: `${name} names the later record ${to}`,
        }
      }
    }
  }
  return undefined
}

function eachTrieLeaf(
  nodes: GraphNodeAccess,
  from: number,
  tries: readonly GraphPathTrie[],
  visit: (targets: GraphTargets) => void,
): void {
  for (const { slot, leaf, below } of tries) {
    const targets = nodes.targetsOf(from, slot)
    if (leaf) {
      visit(targets)
    }
    if (below.length) {
      for (const target of targets) {
        eachTrieLeaf(nodes, target, below, visit)
      }
    }
  }
}

export function richSBOMW3bBreaks(
  nodes: GraphNodeAccess,
  size: number,
  dependencies: readonly number[],
  workspaces: readonly number[],
  limit = Infinity,
): Promise<{ workspace: number; member: number }[]> {
  return graphReachedWithinBreaks(
    SPEC.reachedWithin,
    nodes,
    size,
    dependencies,
    workspaces,
    limit,
  )
}

export async function graphReachedWithinBreaks(
  within: GraphReachedWithin,
  nodes: GraphNodeAccess,
  size: number,
  dependencies: readonly number[],
  workspaces: readonly number[],
  limit = Infinity,
): Promise<{ workspace: number; member: number }[]> {
  const MEMBERS = within.within
  const DEPENDS_ON = within.step
  const isModule = (dependency: number) =>
    nodes.kindOf(dependency) === within.kind &&
    nodes.formOf(dependency).index === within.form
  if (!dependencies.some(isModule)) {
    return []
  }
  const listedBy = new Int32Array(size)
  const listers = new Map<number, number[]>()
  for (const [index, workspace] of workspaces.entries()) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    for (const member of nodes.targetsOf(workspace, MEMBERS)) {
      let listing = listers.get(member)
      if (!listing) {
        listing = []
        listers.set(member, listing)
      }
      if (listing.at(-1) !== index) {
        listedBy[member] = listing.push(index)
      }
    }
  }
  // A module dependency on a member every workspace lists breaks nothing.
  const riskyMember = (dependency: number) => {
    const member = isModule(dependency)
      ? nodes.targetsOf(dependency, within.target)[0]
      : undefined
    return member !== undefined && listedBy[member] !== workspaces.length
      ? member
      : undefined
  }
  const pending: number[] = []
  for (const dependency of dependencies) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    if (riskyMember(dependency) !== undefined) {
      pending.push(dependency)
    }
  }
  if (!pending.length) {
    return []
  }
  const relevant = await reachingAny(
    nodes,
    size,
    dependencies,
    pending,
    DEPENDS_ON,
  )
  const below = await riskyBelow(nodes, size, relevant, riskyMember, DEPENDS_ON)
  // One walk serves every member the same workspaces list, so a shared
  // member's tree is walked once.
  const checks = new Map<string, { listing: number[]; roots: number[] }>()
  const rootsFor = (listing: number[]) => {
    const key = listing.join()
    let check = checks.get(key)
    if (!check) {
      check = { listing, roots: [] }
      checks.set(key, check)
    }
    return check.roots
  }
  const addRoots = (listing: number[], targets: RichSBOMTargets) => {
    for (const root of targets) {
      if (relevant[root]) {
        rootsFor(listing).push(root)
      }
    }
  }
  for (const [member, listing] of listers) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    eachTrieLeaf(nodes, member, within.listed, targets =>
      addRoots(listing, targets),
    )
  }
  for (const [index, workspace] of workspaces.entries()) {
    eachTrieLeaf(nodes, workspace, within.own, targets =>
      addRoots([index], targets),
    )
  }
  const seen = new Int32Array(size)
  const counted = new Int32Array(size)
  const countedSets = new Map<readonly number[], number>()
  const membersOf = new Map<number, Set<number>>()
  const breaks: { workspace: number; member: number }[] = []
  let pass = 0
  for (const { listing, roots } of checks.values()) {
    pass++
    const reached: number[] = []
    const reach = (member: number) => {
      if (counted[member] !== pass) {
        counted[member] = pass
        reached.push(member)
      }
    }
    const walk = [...roots]
    while (walk.length) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const dependency = walk.pop() ?? 0
      if (seen[dependency] === pass) {
        continue
      }
      seen[dependency] = pass
      const known = below[dependency]
      if (known !== MANY) {
        if (known && countedSets.get(known) !== pass) {
          countedSets.set(known, pass)
          known.forEach(reach)
        }
        continue
      }
      const member = riskyMember(dependency)
      if (member !== undefined) {
        reach(member)
      }
      for (const to of nodes.targetsOf(dependency, DEPENDS_ON)) {
        if (relevant[to] && seen[to] !== pass) {
          walk.push(to)
        }
      }
    }
    if (!reached.length) {
      continue
    }
    for (const index of listing) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const workspace = workspaces[index] ?? 0
      let members = membersOf.get(index)
      if (!members) {
        members = new Set(nodes.targetsOf(workspace, MEMBERS))
        membersOf.set(index, members)
      }
      for (const member of reached) {
        if (!members.has(member)) {
          // Each break is reported once.
          members.add(member)
          if (breaks.push({ workspace, member }) >= limit) {
            return breaks
          }
        }
      }
    }
  }
  return breaks.sort((a, b) => a.workspace - b.workspace || a.member - b.member)
}

async function reachingAny(
  nodes: GraphNodeAccess,
  size: number,
  dependencies: readonly number[],
  targets: number[],
  DEPENDS_ON: number,
): Promise<Uint8Array> {
  const start = new Int32Array(size + 1)
  for (const dependency of dependencies) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    for (const to of nodes.targetsOf(dependency, DEPENDS_ON)) {
      start[to + 1] = (start[to + 1] ?? 0) + 1
    }
  }
  for (let at = 0; at < size; at++) {
    start[at + 1] = (start[at + 1] ?? 0) + (start[at] ?? 0)
  }
  const fill = start.slice(0, size)
  const sources = new Int32Array(start[size] ?? 0)
  for (const dependency of dependencies) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    for (const to of nodes.targetsOf(dependency, DEPENDS_ON)) {
      sources[fill[to] ?? 0] = dependency
      fill[to] = (fill[to] ?? 0) + 1
    }
  }
  const reaching = new Uint8Array(size)
  for (const target of targets) {
    reaching[target] = 1
  }
  while (targets.length) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    const target = targets.pop() ?? 0
    const end = start[target + 1] ?? 0
    for (let edge = start[target] ?? 0; edge < end; edge++) {
      const from = sources[edge] ?? 0
      if (!reaching[from]) {
        reaching[from] = 1
        targets.push(from)
      }
    }
  }
  return reaching
}

const MANY: readonly number[] = []

// Below a dependency, the sorted risky members it reaches. Sets are shared
// where one stands for another, and past a budget linear in the graph a set is
// left to the walk.
async function riskyBelow(
  nodes: GraphNodeAccess,
  size: number,
  relevant: Uint8Array,
  riskyMember: (dependency: number) => number | undefined,
  DEPENDS_ON: number,
): Promise<(readonly number[] | undefined)[]> {
  const start = new Int32Array(size + 1)
  const targets: number[] = []
  for (let at = 0; at < size; at++) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    for (const to of relevant[at] ? nodes.targetsOf(at, DEPENDS_ON) : []) {
      if (relevant[to]) {
        targets.push(to)
      }
    }
    start[at + 1] = targets.length
  }
  const edges = { start, targets: Int32Array.from(targets) }
  let budget = 8 * (size + targets.length)
  const below: (readonly number[] | undefined)[] = []
  // Edges inside a component find nothing below yet; its members' own risky
  // members stand in for them.
  await forEachStronglyConnected(edges, component => {
    if (!relevant[component[0] ?? 0]) {
      return
    }
    const own: number[] = []
    const sets = new Set<readonly number[]>()
    for (const at of component) {
      const member = riskyMember(at)
      if (member !== undefined) {
        own.push(member)
      }
      const end = start[at + 1] ?? 0
      for (let edge = start[at] ?? 0; edge < end; edge++) {
        const known = below[edges.targets[edge] ?? 0]
        if (known) {
          sets.add(known)
        }
      }
    }
    const known = sets.has(MANY) ? MANY : unionOf([...sets], own)
    for (const at of component) {
      below[at] = known
    }
  })
  return below

  function unionOf(
    sets: readonly (readonly number[])[],
    own: readonly number[],
  ): readonly number[] {
    const [only] = sets
    if (
      only &&
      sets.length === 1 &&
      own.every(member => includes(only, member))
    ) {
      return only
    }
    const cost = own.length + sets.reduce((sum, set) => sum + set.length, 0)
    if (cost > budget) {
      return MANY
    }
    budget -= cost
    return sortedUniq([...own, ...sets.flat()])
  }
}

function includes(sorted: readonly number[], member: number): boolean {
  let low = 0
  let high = sorted.length
  while (low < high) {
    const middle = (low + high) >>> 1
    if ((sorted[middle] ?? 0) < member) {
      low = middle + 1
    } else {
      high = middle
    }
  }
  return sorted[low] === member
}

export function richSBOMHeaderBreak(
  doc: readonly unknown[],
): RichSBOMBreak | undefined {
  const broken = graphHeaderBreak(SPEC, doc)
  return broken && richSBOMBreak(broken)
}

export function graphHeaderBreak(
  spec: GraphSpec,
  doc: unknown,
): GraphBreak | undefined {
  const { header, version: versionRule } = spec.rules
  if (!Array.isArray(doc)) {
    return { rule: header, detail: 'the document is no array of records' }
  }
  const [first]: unknown[] = doc
  if (!isObject(first) || first[spec.typeMember] !== spec.headerType) {
    return {
      rule: header,
      detail: 'the first record is no header',
    }
  }
  if (first['format'] !== spec.format) {
    return {
      rule: header,
      detail: `the header's format is not ${spec.format}`,
    }
  }
  if (!('version' in first)) {
    return {
      rule: versionRule,
      detail: 'the header has no version',
    }
  }
  const version = first['version']
  if (version === spec.version) {
    return undefined
  }
  return {
    rule: versionRule,
    detail:
      typeof version === 'number'
        ? `no reader for version ${version}`
        : `the header's version is ${jsonTypeOf(version)}, not a number`,
  }
}

function jsonTypeOf(value: unknown): string {
  if (value === null || value === undefined) {
    return `${value}`
  }
  if (Array.isArray(value)) {
    return 'an array'
  }
  return typeof value === 'object' ? 'an object' : `a ${typeof value}`
}

export const RECORD_OTHER = -1
export const RECORD_BODY = -2
export const RECORD_SCOPED = -3

// A record's kind index, or one of the codes above.
export function classifyGraphRecords(
  doc: readonly unknown[],
  spec: GraphSpec = SPEC,
): { codes: Int32Array; outOfBlock: { at: number; detail: string }[] } {
  const codes = new Int32Array(doc.length)
  const outOfBlock: { at: number; detail: string }[] = []
  let block = 0
  let scoped = false
  for (const [at, record] of doc.entries()) {
    const type = isObject(record) ? record[spec.typeMember] : undefined
    if (type === spec.overlayType && isObject(record)) {
      block = spec.blocks.length
      if ('scope' in record) {
        scoped = true
        codes[at] = RECORD_SCOPED
        continue
      }
      if (scoped) {
        outOfBlock.push({ at, detail: 'a body after a scoped overlay' })
      }
      codes[at] = RECORD_BODY
      continue
    }
    const kind = typeof type === 'string' ? spec.kindIndex.get(type) : undefined
    if (kind === undefined) {
      codes[at] = RECORD_OTHER
      continue
    }
    const order = spec.kinds[kind]?.block ?? 0
    if (order < block) {
      outOfBlock.push({ at, detail: `a ${String(type)} out of its block` })
    }
    block = Math.max(block, order)
    codes[at] = kind
  }
  return { codes, outOfBlock }
}

export type RichSBOMRecordClass = RichSBOMKind | 'body' | 'scoped' | undefined

export function classifyRichSBOMRecords(doc: readonly unknown[]): {
  classes: RichSBOMRecordClass[]
  outOfBlock: { at: number; detail: string }[]
} {
  const { codes, outOfBlock } = classifyGraphRecords(doc)
  const classes = Array.from(codes, (code): RichSBOMRecordClass =>
    code === RECORD_BODY
      ? 'body'
      : code === RECORD_SCOPED
        ? 'scoped'
        : RICH_SBOM_KINDS[code],
  )
  return { classes, outOfBlock }
}
