import { sortedUniq } from '../util/arrays.js'
import {
  RICH_SBOM_BLOCKS,
  RICH_SBOM_FORMAT,
  RICH_SBOM_VERSION,
  isObject,
  isRichSBOMKind,
  isRichSBOMOverlayBody,
  richSBOMSlot,
} from './document.js'
import { forEachStronglyConnected } from '../util/sharing.js'
import { shouldYieldEventLoop, yieldEventLoop } from '../util/yield.js'

import type { RichSBOMKind, RichSBOMSlot } from './document.js'

// Rules the builder and the validator both enforce, written once.

export type RichSBOMBreak = {
  rule:
    | 'E5'
    | 'W0'
    | 'W3'
    | 'W3c'
    | 'W3d'
    | 'W4'
    | 'W10'
    | 'W11'
    | 'W12'
    | 'W14'
  detail: string
}

export type RichSBOMTargets = Int32Array | readonly number[]

export type RichSBOMNodeAccess = {
  kindOf(node: number): RichSBOMKind
  slotsOf(node: number): readonly RichSBOMSlot[]
  targetsOf(node: number, slot: number): RichSBOMTargets
  // A member's key or a group's name, equal exactly when those are.
  keyOf(node: number): unknown
}

type NodeRule = (
  nodes: RichSBOMNodeAccess,
  node: number,
) => RichSBOMBreak | undefined

const w14: NodeRule = (nodes, producer) =>
  nodes.targetsOf(producer, 0).length
    ? undefined
    : { rule: 'W14', detail: 'the producer has no workspace' }

const w3: NodeRule = (nodes, workspace) => {
  const [root] = nodes.targetsOf(workspace, 0)
  return root !== undefined && nodes.targetsOf(workspace, 1).includes(root)
    ? undefined
    : { rule: 'W3', detail: 'the workspace root is none of its members' }
}

const w3c: NodeRule = (nodes, workspace) => {
  const members = nodes.targetsOf(workspace, 1)
  const keys = new Set<unknown>()
  for (const member of members) {
    keys.add(nodes.keyOf(member))
  }
  return keys.size === members.length
    ? undefined
    : { rule: 'W3c', detail: 'two members of the workspace have one key' }
}

export const breaksW4: NodeRule = (nodes, node) => {
  for (const [slot, { name, arity }] of nodes.slotsOf(node).entries()) {
    const targets = nodes.targetsOf(node, slot)
    if (arity === 'set') {
      for (let at = 1; at < targets.length; at++) {
        if ((targets[at - 1] ?? 0) >= (targets[at] ?? 0)) {
          return {
            rule: 'W4',
            detail: `${name} is not ascending without repeats`,
          }
        }
      }
    } else if (targets.length > 1 && new Set(targets).size < targets.length) {
      return { rule: 'W4', detail: `${name} repeats an entry` }
    }
  }
  return undefined
}

const replacementW12: NodeRule = (nodes, replacement) => {
  const [from] = nodes.targetsOf(replacement, 0)
  const [to] = nodes.targetsOf(replacement, 1)
  // Nodes of two kinds are two nodes, so a subject alone tells its form.
  const subject = (dependency: number | undefined) =>
    dependency === undefined ? undefined : nodes.targetsOf(dependency, 0)[0]
  return from !== undefined && from !== to && subject(from) === subject(to)
    ? undefined
    : {
        rule: 'W12',
        detail: 'from and to are not two dependencies of one package or member',
      }
}

const groupW12: NodeRule = (nodes, group) => {
  const replacements = nodes.targetsOf(group, 1)
  const froms = new Set<number | undefined>()
  const tos: (number | undefined)[] = []
  for (const replacement of replacements) {
    froms.add(nodes.targetsOf(replacement, 0)[0])
    tos.push(nodes.targetsOf(replacement, 1)[0])
  }
  return froms.size === replacements.length && !tos.some(to => froms.has(to))
    ? undefined
    : {
        rule: 'W12',
        detail: 'two replacements of the group share a from, or a to is a from',
      }
}

export const RICH_SBOM_NODE_RULES: {
  readonly [Kind in RichSBOMKind]: readonly NodeRule[]
} = {
  producer: [w14],
  workspace: [w3, w3c],
  member: [],
  dependencyGroup: [groupW12],
  dependency: [],
  replacement: [replacementW12],
  package: [],
}

export function richSBOMNodeBreak(
  nodes: RichSBOMNodeAccess,
  node: number,
): RichSBOMBreak | undefined {
  for (const rule of RICH_SBOM_NODE_RULES[nodes.kindOf(node)]) {
    const broken = rule(nodes, node)
    if (broken) {
      return broken
    }
  }
  return undefined
}

// Alike groups are one group once stored (W8), so only groups that differ
// break W3d; the builder trusts its host to name them apart.
export function richSBOMW3dBreak(
  groups: Iterable<number>,
  nameOf: (group: number) => unknown,
  alike: (a: number, b: number) => boolean,
): RichSBOMBreak | undefined {
  const named = new Map<unknown, number>()
  for (const group of groups) {
    const name = nameOf(group)
    const first = named.get(name)
    if (first === undefined) {
      named.set(name, group)
    } else if (first !== group && !alike(first, group)) {
      return { rule: 'W3d', detail: 'two groups of the member have one name' }
    }
  }
  return undefined
}

export const breaksW3d: NodeRule = (nodes, member) =>
  richSBOMW3dBreak(
    nodes.targetsOf(member, GROUPS),
    group => nodes.keyOf(group),
    (a, b) =>
      nodes
        .slotsOf(a)
        .every((_, slot) =>
          equalTargets(nodes.targetsOf(a, slot), nodes.targetsOf(b, slot)),
        ),
  )

function equalTargets(a: RichSBOMTargets, b: RichSBOMTargets): boolean {
  return a.length === b.length && a.every((target, at) => target === b[at])
}

export function breaksW10(
  nodes: RichSBOMNodeAccess,
  node: number,
  inOneCycle: (from: number, to: number) => boolean,
): RichSBOMBreak | undefined {
  for (const [slot, { name }] of nodes.slotsOf(node).entries()) {
    if (name === 'member') {
      continue
    }
    for (const to of nodes.targetsOf(node, slot)) {
      if (to >= node && !(name === 'dependsOn' && inOneCycle(node, to))) {
        return { rule: 'W10', detail: `${name} names the later record ${to}` }
      }
    }
  }
  return undefined
}

const MEMBERS = richSBOMSlot('workspace', 'members')
const UNREACHED = richSBOMSlot('workspace', 'unreached')
const GROUPS = richSBOMSlot('member', 'dependencyGroups')
const DIRECT = richSBOMSlot('dependencyGroup', 'direct')
const REPLACEMENTS = richSBOMSlot('dependencyGroup', 'replacements')
const TO = richSBOMSlot('replacement', 'to')
const DEPENDS_ON = richSBOMSlot('dependency', 'dependsOn')

export async function richSBOMW3bBreaks(
  nodes: RichSBOMNodeAccess,
  size: number,
  dependencies: readonly number[],
  workspaces: readonly number[],
  limit = Infinity,
): Promise<{ workspace: number; member: number }[]> {
  const isModule = (dependency: number) =>
    nodes.slotsOf(dependency)[0]?.name === 'member'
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
      ? nodes.targetsOf(dependency, 0)[0]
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
  const relevant = await reachingAny(nodes, size, dependencies, pending)
  const below = await riskyBelow(nodes, size, relevant, riskyMember)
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
    for (const group of nodes.targetsOf(member, GROUPS)) {
      addRoots(listing, nodes.targetsOf(group, DIRECT))
      for (const replacement of nodes.targetsOf(group, REPLACEMENTS)) {
        addRoots(listing, nodes.targetsOf(replacement, TO))
      }
    }
  }
  for (const [index, workspace] of workspaces.entries()) {
    addRoots([index], nodes.targetsOf(workspace, UNREACHED))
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
  nodes: RichSBOMNodeAccess,
  size: number,
  dependencies: readonly number[],
  targets: number[],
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
  nodes: RichSBOMNodeAccess,
  size: number,
  relevant: Uint8Array,
  riskyMember: (dependency: number) => number | undefined,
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
  const [header] = doc
  if (!isObject(header) || header['type'] !== 'header') {
    return { rule: 'W0', detail: 'the first record is no header' }
  }
  if (header['format'] !== RICH_SBOM_FORMAT) {
    return {
      rule: 'W0',
      detail: `the header's format is not ${RICH_SBOM_FORMAT}`,
    }
  }
  if (!('version' in header)) {
    return { rule: 'E5', detail: 'the header has no version' }
  }
  const version = header['version']
  if (version === RICH_SBOM_VERSION) {
    return undefined
  }
  return {
    rule: 'E5',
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

export type RichSBOMRecordClass = RichSBOMKind | 'body' | 'scoped' | undefined

export function classifyRichSBOMRecords(doc: readonly unknown[]): {
  classes: RichSBOMRecordClass[]
  outOfBlock: { at: number; detail: string }[]
} {
  const classes: RichSBOMRecordClass[] = []
  const outOfBlock: { at: number; detail: string }[] = []
  let block = 0
  let scoped = false
  for (const [at, record] of doc.entries()) {
    const type = isObject(record) ? record['type'] : undefined
    if (type === 'overlay' && isObject(record)) {
      block = RICH_SBOM_BLOCKS.length
      if (!isRichSBOMOverlayBody(record)) {
        scoped = true
        classes.push('scoped')
        continue
      }
      if (scoped) {
        outOfBlock.push({ at, detail: 'a body after a scoped overlay' })
      }
      classes.push('body')
    } else if (isRichSBOMKind(type)) {
      const order = RICH_SBOM_BLOCKS.indexOf(type)
      if (order < block) {
        outOfBlock.push({ at, detail: `a ${type} out of its block` })
      }
      block = Math.max(block, order)
      classes.push(type)
    } else {
      classes.push(undefined)
    }
  }
  return { classes, outOfBlock }
}
