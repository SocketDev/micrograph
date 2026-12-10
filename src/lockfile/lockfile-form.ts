import { arrayUniq } from '../util/arrays.js'
import { compareCodeUnits } from '../util/canonical-json.js'
import { richSBOMSlot } from '../format/document.js'
import { equalInts } from '../util/int-list-index.js'
import { LockfileWorkspace, lockfileGraph } from './lockfile-encoding.js'
import { RankableEdges, rankInOrder } from '../util/refine-in-order.js'
import { shouldYieldEventLoop, yieldEventLoop } from '../util/yield.js'

import type { RichSBOMNodeAccess } from '../format/core-rules.js'
import type {
  LockfileEncoding,
  LockfileGraph,
  LockfileOrder,
} from './lockfile-encoding.js'

const MEMBERS = richSBOMSlot('workspace', 'members')
const UNREACHED = richSBOMSlot('workspace', 'unreached')
const GROUPS = richSBOMSlot('member', 'dependencyGroups')
const DIRECT = richSBOMSlot('dependencyGroup', 'direct')
const REPLACEMENTS = richSBOMSlot('dependencyGroup', 'replacements')
const FROM = richSBOMSlot('replacement', 'from')
const TO = richSBOMSlot('replacement', 'to')
const DEPENDS_ON = richSBOMSlot('dependency', 'dependsOn')

export type RichSBOMLockfileSubject =
  | { package: string; unresolved?: true }
  | { member: string }

export type RichSBOMLockfileDocument = {
  readonly nodes: RichSBOMNodeAccess
  subjectOf(dependency: number): RichSBOMLockfileSubject
  // The dependencies a member of the workspace declares (§8); without them,
  // which unreached a workspace lists is not checked.
  readonly declaredBy:
    | ((workspace: number, member: number) => readonly number[])
    | undefined
}

// Labels are numbered in §5's order of packages and members, so they compare
// as numbers. A content is its label, doubled, plus one when unresolved.
class Labels implements LockfileOrder {
  private readonly contents: Int32Array

  constructor(doc: RichSBOMLockfileDocument, dependencies: readonly number[]) {
    const texts = dependencies.map((dependency): [number, string, boolean] => {
      const subject = doc.subjectOf(dependency)
      return 'package' in subject
        ? [dependency, `0${subject.package}`, subject.unresolved === true]
        : [dependency, `1${subject.member}`, false]
    })
    const labelOf = new Map(
      arrayUniq(texts.map(([, text]) => text))
        .sort(compareCodeUnits)
        .map((text, label) => [text, label]),
    )
    this.contents = new Int32Array(
      dependencies.reduce((most, at) => Math.max(most, at + 1), 0),
    )
    for (const [dependency, text, unresolved] of texts) {
      this.contents[dependency] =
        (labelOf.get(text) ?? -1) * 2 + Number(unresolved)
    }
  }

  of(dependency: number): number {
    return this.contents[dependency] ?? -1
  }

  labelOf(content: number): number {
    return content >> 1
  }

  compareLabels(a: number, b: number): number {
    return a - b
  }

  compareContents(a: number, b: number): number {
    return a - b
  }
}

// A member's trees, one position per dependency and set of replacements it is
// read under, so groups with the same replacements share their readings.
class MemberTrees {
  private readonly contents: number[] = []
  private readonly children: number[][] = []
  private readonly positions: Map<number, number>[] = []
  private readonly pending: {
    position: number
    dependency: number
    context: number
  }[] = []

  constructor(
    private readonly nodes: RichSBOMNodeAccess,
    private readonly labels: Labels,
    private readonly contexts: readonly ReadonlyMap<number, number>[],
  ) {}

  has(context: number, dependency: number): boolean {
    return this.positions[context]?.has(dependency) ?? false
  }

  position(context: number, dependency: number): number {
    const positions = (this.positions[context] ??= new Map())
    let position = positions.get(dependency)
    if (position === undefined) {
      position = this.contents.push(this.labels.of(dependency)) - 1
      this.children.push([])
      positions.set(dependency, position)
      this.pending.push({ position, dependency, context })
    }
    return position
  }

  async read(): Promise<void> {
    for (let next = this.pending.pop(); next; next = this.pending.pop()) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const { position, dependency, context } = next
      const replaced = this.contexts[context] ?? new Map<number, number>()
      const children = this.children[position] ?? []
      for (const child of this.nodes.targetsOf(dependency, DEPENDS_ON)) {
        children.push(this.position(context, replaced.get(child) ?? child))
      }
    }
  }

  async graph(): Promise<LockfileGraph> {
    await this.read()
    return lockfileGraph(this.contents, this.children)
  }
}

type Group = {
  at: number
  direct: number[]
  replacements: [number, number][]
}

// Costs the size of every group's tree, not of the document.
export async function richSBOMW13Breaks(
  doc: RichSBOMLockfileDocument,
  dependencies: readonly number[],
  workspaces: readonly number[],
): Promise<{ workspace: number; detail: string }[]> {
  const labels = new Labels(doc, dependencies)
  const breaks: { workspace: number; detail: string }[] = []
  for (const workspace of workspaces) {
    const detail = await lockfileFormBreak(doc, labels, workspace)
    if (detail !== undefined) {
      breaks.push({ workspace, detail })
    }
  }
  return breaks
}

async function lockfileFormBreak(
  doc: RichSBOMLockfileDocument,
  labels: Labels,
  workspace: number,
): Promise<string | undefined> {
  const { nodes } = doc
  const encoder = new LockfileWorkspace(labels)
  const contextIds = new Map([['', 0]])
  const contexts: ReadonlyMap<number, number>[] = [new Map()]
  const groups: Group[] = []
  for (const member of nodes.targetsOf(workspace, MEMBERS)) {
    const trees = new MemberTrees(nodes, labels, contexts)
    const memberContexts = new Set<number>()
    const directs: number[][] = []
    for (const group of nodes.targetsOf(member, GROUPS)) {
      const replacements = Array.from(
        nodes.targetsOf(group, REPLACEMENTS),
        (replacement): [number, number] => [
          nodes.targetsOf(replacement, FROM)[0] ?? -1,
          nodes.targetsOf(replacement, TO)[0] ?? -1,
        ],
      )
      const direct = [...nodes.targetsOf(group, DIRECT)]
      groups.push({ at: group, direct, replacements })
      const key = replacements.map(pair => pair.join(':')).join()
      let context = contextIds.get(key)
      if (context === undefined) {
        context = contexts.push(new Map(replacements)) - 1
        contextIds.set(key, context)
      }
      memberContexts.add(context)
      directs.push(
        direct.map(dependency => trees.position(context, dependency)),
      )
      await trees.read()
    }
    const declared = (doc.declaredBy?.(workspace, member) ?? []).map(
      dependency => {
        const context = [...memberContexts].find(context =>
          trees.has(context, dependency),
        )
        return trees.position(context ?? 0, dependency)
      },
    )
    await encoder.addMember(await trees.graph(), directs, declared)
  }
  const unread = new MemberTrees(nodes, labels, contexts)
  const unreached = [...nodes.targetsOf(workspace, UNREACHED)]
  for (const dependency of unreached) {
    unread.position(0, dependency)
  }
  await encoder.addMember(await unread.graph(), [])
  return await differs(doc, labels, await encoder.finish(), groups, unreached)
}

async function differs(
  doc: RichSBOMLockfileDocument,
  labels: Labels,
  encoding: LockfileEncoding,
  groups: readonly Group[],
  unreached: readonly number[],
): Promise<string | undefined> {
  const { nodes } = doc
  const recorded: number[] = []
  const localOf = new Map<number, number>()
  const local = (dependency: number) => {
    let at = localOf.get(dependency)
    if (at === undefined) {
      at = recorded.push(dependency) - 1
      localOf.set(dependency, at)
    }
    return at
  }
  for (const { direct, replacements } of groups) {
    direct.forEach(local)
    for (const [from, to] of replacements) {
      local(from)
      local(to)
    }
  }
  unreached.forEach(local)
  const edges = new RankableEdges()
  for (let at = 0; at < recorded.length; at++) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    for (const child of nodes.targetsOf(recorded[at] ?? -1, DEPENDS_ON)) {
      edges.target(local(child))
    }
    edges.endList(false)
    edges.endNode()
  }
  const written = recorded.length
  if (encoding.contents.length !== written) {
    return 'its dependencies are not the ones its trees are written as'
  }
  for (const targets of encoding.dependsOn) {
    for (let at = 0; at < targets.length; at++) {
      edges.target((targets[at] ?? -1) + written)
    }
    edges.endList(false)
    edges.endNode()
  }
  const size = 2 * written
  const firsts = new Int32Array(size)
  for (const [at, dependency] of recorded.entries()) {
    firsts[at] = labels.of(dependency)
  }
  firsts.set(encoding.contents, written)
  const rank = await rankInOrder({
    size,
    ...edges.arrays(),
    compareFirst: (a, b) => (firsts[a] ?? -1) - (firsts[b] ?? -1),
  })
  const rankOf = (node: number) => rank[node] ?? -1
  const ofDocument = (dependency: number) => rankOf(local(dependency))
  const ofEncoding = (dependency: number) => rankOf(dependency + written)
  const sides = new Uint8Array(size)
  const mark = (node: number, side: number) => {
    const at = rankOf(node)
    sides[at] = (sides[at] ?? 0) | side
  }
  for (let at = 0; at < written; at++) {
    mark(at, 1)
    mark(at + written, 2)
  }
  if (sides.some(side => side === 1 || side === 2)) {
    return 'its dependencies are not the ones its trees are written as'
  }
  const pair = ([from, to]: [number, number], of: (n: number) => number) =>
    `${of(from)}:${of(to)}`
  for (const [index, group] of groups.entries()) {
    const encoded = encoding.groups[index]
    if (
      !encoded ||
      !equalInts(group.direct.map(ofDocument), encoded.direct.map(ofEncoding))
    ) {
      return `group ${group.at} has direct dependencies its tree does not write`
    }
    const have = group.replacements.map(r => pair(r, ofDocument)).sort()
    const want = encoded.replacements.map(r => pair(r, ofEncoding)).sort()
    if (have.join() !== want.join()) {
      return `group ${group.at} has replacements its tree does not write`
    }
  }
  if (!doc.declaredBy) {
    return undefined
  }
  // Which dependencies a member records is not in the document, so only the
  // unreached it lists are checked, not the ones it might leave out.
  const listable = new Set(encoding.unreached.map(ofEncoding))
  const unlisted = unreached.find(
    dependency => !listable.has(ofDocument(dependency)),
  )
  return unlisted === undefined
    ? undefined
    : `it lists ${unlisted} as unreached, which a group reads alike`
}
