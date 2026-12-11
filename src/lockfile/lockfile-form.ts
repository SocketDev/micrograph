import { graphKindAt } from '../graph/graph-spec.js'
import { compareCodeUnits } from '../util/canonical-json.js'
import { equalInts } from '../util/int-list-index.js'
import { LockfileWorkspace, lockfileGraph } from './lockfile-encoding.js'
import { RankableEdges, rankInOrder } from '../util/refine-in-order.js'
import { shouldYieldEventLoop, yieldEventLoop } from '../util/yield.js'

import type {
  GraphExtension,
  GraphExtensionBreak,
  GraphExtensionInput,
  GraphExtensionParams,
} from '../graph/graph-extensions.js'
import type { GraphNodeAccess } from '../graph/graph-spec.js'
import type {
  LockfileEncoding,
  LockfileGraph,
  LockfileOrder,
} from './lockfile-encoding.js'

type Shape = {
  readonly scope: number
  readonly members: number
  readonly member: number
  readonly groups: number
  readonly group: number
  readonly groupName: string
  readonly unreached: number
  readonly direct: number
  readonly replacements: number
  readonly from: number
  readonly to: number
  readonly dependency: number
  readonly dependsOn: number
  readonly via: number
  readonly flags: readonly number[]
  readonly labels: readonly number[]
  readonly declarations: string
}

function shapeOf(params: GraphExtensionParams): Shape {
  const scope = params.kind('scope')
  const members = params.slot(scope, 'members')
  const member = params.targetOf(scope, members)
  const groups = params.slot(member, 'groups')
  const walk = params.walk('walk')
  const unreached = params.walk('unreached')
  const { rewrite } = walk
  params.expect(
    walk.from === params.targetOf(member, groups),
    'walks from no group its members list',
  )
  params.expect(rewrite !== undefined, 'walks with no replacements')
  params.expect(
    unreached.from === scope &&
      unreached.node === walk.node &&
      unreached.step === walk.step,
    'reads its unreached otherwise than its groups',
  )
  const via = params.slot(walk.node, 'via')
  return {
    scope,
    members,
    member,
    groups,
    group: walk.from,
    groupName: graphKindAt(params.spec, walk.from).name,
    unreached: unreached.roots,
    direct: walk.roots,
    replacements: rewrite?.slot ?? -1,
    from: rewrite?.from ?? -1,
    to: rewrite?.to ?? -1,
    dependency: walk.node,
    dependsOn: walk.step,
    via,
    flags: params.flags(walk.node, 'flags'),
    labels: params.kinds('labels'),
    declarations: params.text('declarations'),
  }
}

type Document = {
  readonly nodes: GraphNodeAccess
  readonly shape: Shape
  // The dependencies a member of the workspace declares (§8); without them,
  // which unreached a workspace lists is not checked.
  readonly declaredBy:
    | ((workspace: number, member: number) => readonly number[])
    | undefined
  readonly groupNamed: (group: number) => string
}

// Labels are numbered in §5's order of the subjects' kinds, then their
// identities, so they compare as numbers. A content is its label, shifted
// left by the number of flags, plus a bit for each flag set.
class Labels implements LockfileOrder {
  private readonly contents: Int32Array
  private readonly shift: number

  constructor({ nodes, shape }: Document, dependencies: readonly number[]) {
    this.shift = shape.flags.length
    const texts = dependencies.map(
      (dependency): [number, number, string, number] => {
        const [subject] = nodes.targetsOf(dependency, shape.via)
        const order = shape.labels.indexOf(
          subject === undefined ? -1 : nodes.kindOf(subject),
        )
        const identity =
          subject === undefined ? undefined : nodes.stringOf(subject, 0)
        if (order < 0 || typeof identity !== 'string') {
          throw new Error(`Record ${dependency} is no dependency`)
        }
        const { flags } = nodes.formOf(dependency)
        return [
          dependency,
          order,
          identity,
          shape.flags.reduce(
            (bits, flag, bit) => bits | (flags[flag] === true ? 1 << bit : 0),
            0,
          ),
        ]
      },
    )
    const keyed = new Map<string, [number, string]>()
    for (const [, order, identity] of texts) {
      keyed.set(`${order} ${identity}`, [order, identity])
    }
    const labelOf = new Map(
      [...keyed.entries()]
        .sort(([, [a, x]], [, [b, y]]) => a - b || compareCodeUnits(x, y))
        .map(([key], label) => [key, label]),
    )
    this.contents = new Int32Array(
      dependencies.reduce((most, at) => Math.max(most, at + 1), 0),
    )
    for (const [dependency, order, identity, bits] of texts) {
      const label = labelOf.get(`${order} ${identity}`) ?? -1
      this.contents[dependency] = label < 0 ? -1 : (label << this.shift) | bits
    }
  }

  of(dependency: number): number {
    return this.contents[dependency] ?? -1
  }

  labelOf(content: number): number {
    return content >> this.shift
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
    private readonly nodes: GraphNodeAccess,
    private readonly dependsOn: number,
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
      for (const child of this.nodes.targetsOf(dependency, this.dependsOn)) {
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

export const LOCKFILE_FORM: GraphExtension = {
  name: 'lockfileForm',
  bind(params) {
    const shape = shapeOf(params)
    return input => lockfileFormBreaks(shape, input)
  },
}

function declaredBy(
  shape: Shape,
  input: GraphExtensionInput,
): Document['declaredBy'] {
  const declared = input.overlayPaths(shape.declarations)
  if (!declared) {
    return undefined
  }
  const levels = declared.subject.levels.map(({ kind }) => kind)
  const scope = levels.indexOf(shape.scope)
  const member = levels.indexOf(shape.member)
  const dependency = levels.indexOf(shape.dependency)
  const byMember = new Map<string, number[]>()
  for (const path of declared.paths) {
    const key = `${path[scope]} ${path[member]}`
    const list = byMember.get(key) ?? []
    list.push(path[dependency] ?? -1)
    byMember.set(key, list)
  }
  return (workspace, member) => byMember.get(`${workspace} ${member}`) ?? []
}

// Costs the size of every group's tree, not of the document.
async function lockfileFormBreaks(
  shape: Shape,
  input: GraphExtensionInput,
): Promise<GraphExtensionBreak[]> {
  const doc: Document = {
    nodes: input.nodes,
    shape,
    declaredBy: declaredBy(shape, input),
    groupNamed: group => `${shape.groupName} ${input.ofKind(shape.group).indexOf(group)}`,
  }
  const labels = new Labels(doc, input.ofKind(shape.dependency))
  const breaks: GraphExtensionBreak[] = []
  for (const workspace of input.ofKind(shape.scope)) {
    const detail = await lockfileFormBreak(doc, labels, workspace)
    if (detail !== undefined) {
      breaks.push({ at: workspace, detail })
    }
  }
  return breaks
}

async function lockfileFormBreak(
  doc: Document,
  labels: Labels,
  workspace: number,
): Promise<string | undefined> {
  const { nodes, shape } = doc
  const encoder = new LockfileWorkspace(labels)
  const contextIds = new Map([['', 0]])
  const contexts: ReadonlyMap<number, number>[] = [new Map()]
  const groups: Group[] = []
  for (const member of nodes.targetsOf(workspace, shape.members)) {
    const trees = new MemberTrees(nodes, shape.dependsOn, labels, contexts)
    const memberContexts = new Set<number>()
    const directs: number[][] = []
    for (const group of nodes.targetsOf(member, shape.groups)) {
      const replacements = Array.from(
        nodes.targetsOf(group, shape.replacements),
        (replacement): [number, number] => [
          nodes.targetsOf(replacement, shape.from)[0] ?? -1,
          nodes.targetsOf(replacement, shape.to)[0] ?? -1,
        ],
      )
      const direct = [...nodes.targetsOf(group, shape.direct)]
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
  const unread = new MemberTrees(nodes, shape.dependsOn, labels, contexts)
  const unreached = [...nodes.targetsOf(workspace, shape.unreached)]
  for (const dependency of unreached) {
    unread.position(0, dependency)
  }
  await encoder.addMember(await unread.graph(), [])
  return await differs(doc, labels, await encoder.finish(), groups, unreached)
}

async function differs(
  doc: Document,
  labels: Labels,
  encoding: LockfileEncoding,
  groups: readonly Group[],
  unreached: readonly number[],
): Promise<string | undefined> {
  const { nodes, shape } = doc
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
    for (const child of nodes.targetsOf(recorded[at] ?? -1, shape.dependsOn)) {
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
      return `${doc.groupNamed(group.at)} has direct dependencies its tree does not write`
    }
    const have = group.replacements.map(r => pair(r, ofDocument)).sort()
    const want = encoded.replacements.map(r => pair(r, ofEncoding)).sort()
    if (have.join() !== want.join()) {
      return `${doc.groupNamed(group.at)} has replacements its tree does not write`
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
