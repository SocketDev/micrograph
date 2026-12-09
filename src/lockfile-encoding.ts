import { arrayUniq, sortedUniq } from './arrays.js'
import { IntListIndex } from './int-list-index.js'
import { shouldYieldEventLoop, yieldEventLoop } from './yield.js'
import { RankableEdges, rankInOrder } from './refine-in-order.js'
import { adjacencyOf, forEachStronglyConnected } from './sharing.js'

export type LockfileGraph = {
  readonly contents: Int32Array
  readonly childStart: Int32Array
  readonly children: Int32Array
}

export async function lockfileGraph(
  contents: readonly number[],
  children: readonly (readonly number[])[],
): Promise<LockfileGraph> {
  const { start, targets } = await adjacencyOf(children)
  return {
    contents: Int32Array.from(contents),
    childStart: start,
    children: targets,
  }
}

export type LockfileOrder = {
  labelOf(content: number): number
  // §5's tie order of packages and members, and of contents.
  compareLabels(a: number, b: number): number
  compareContents(a: number, b: number): number
}

export type LockfileMember = {
  readonly groups: number[]
  readonly declarations: number[][]
  // -1 where the group's tree does not reach the position.
  readonly uses: number[][]
}

export type LockfileEncoding = {
  readonly contents: Int32Array
  readonly dependsOn: Int32Array[]
  readonly dependencyOf: Int32Array
  readonly groups: {
    readonly direct: number[]
    // Sorted by from.
    readonly replacements: [number, number][]
  }[]
  readonly unreached: number[]
}

type Group = {
  readonly direct: number[]
  readonly reachedList: number
  readonly reached: Int32Array
  readonly usedLabels: Int32Array
  readonly usedIds: Int32Array
}

// A key is [content, ...refs], refs sorted without repeats. A ref >= 0 is a
// package or member, read as its usual dependency; ~d is the dependency d.
type Key = Int32Array

export class LockfileWorkspace {
  private readonly keys = new IntListIndex()
  private readonly groups: Group[] = []
  // Groups that reach alike trees share one copy of each list.
  private readonly lists = new IntListIndex()
  // `listed`: a declaration's that no group of its member reaches, read only
  // as unreached; any other is dropped where a group reads it alike.
  private readonly unreached: { id: number; listed: boolean }[] = []
  private readonly declared: number[] = []
  private exact = false

  constructor(private readonly order: LockfileOrder) {}

  async addMember(
    graph: LockfileGraph,
    groupDirects: readonly (readonly number[])[],
    declarations: readonly number[] = [],
    asked: readonly number[] = [],
  ): Promise<LockfileMember> {
    const reading = new MemberReading(graph, this.order)
    const anyGroup = new Uint8Array(graph.contents.length)
    const groupsReached: { direct: readonly number[]; reached: number[] }[] = []
    for (const direct of groupDirects) {
      const reached = await reading.reach(direct)
      for (const position of reached) {
        anyGroup[position] = 1
      }
      groupsReached.push({ direct, reached })
    }
    // A declared copy no group reaches may still be alike to one a group
    // reaches: both are one dependency (§5).
    const alike = declarations.some(position => !anyGroup[position])
      ? await reading.alike()
      : undefined
    const classAt = (position: number) =>
      alike ? at(alike, position) : position
    const read = new Map<number, number[]>()
    for (const position of declarations) {
      read.set(classAt(position), [])
    }
    const groupIds: number[] = []
    const asks: number[][] = []
    const inGroup = asked.length
      ? new Uint8Array(graph.contents.length)
      : undefined
    for (const { direct, reached } of groupsReached) {
      const idAt = await this.readGroup(reading, reached)
      if (inGroup) {
        inGroup.fill(0)
        for (const position of reached) {
          inGroup[position] = 1
        }
        asks.push(
          asked.map(position => (inGroup[position] ? idAt(position) : -1)),
        )
      } else {
        asks.push([])
      }
      const uses = new Map<number, number>()
      const twice = new Set<number>()
      const throughEdge = new Set<number>()
      for (const position of reached) {
        const label = reading.labelAt(position)
        const id = idAt(position)
        const before = uses.get(label)
        if (before !== undefined && before !== id) {
          twice.add(label)
        }
        uses.set(label, id)
        for (const child of reading.childrenOf(position)) {
          throughEdge.add(reading.labelAt(child))
        }
        read.get(classAt(position))?.push(id)
      }
      const usedLabels: number[] = []
      const usedIds: number[] = []
      for (const [label, id] of uses) {
        if (!twice.has(label) && throughEdge.has(label)) {
          usedLabels.push(label)
          usedIds.push(id)
        }
      }
      const reachedList = this.lists.intern(
        Int32Array.from(arrayUniq(reached.map(idAt))),
      )
      groupIds.push(
        this.groups.push({
          direct: arrayUniq(direct.map(idAt)),
          reachedList,
          reached: this.lists.at(reachedList),
          usedLabels: this.lists.at(
            this.lists.intern(Int32Array.from(usedLabels)),
          ),
          usedIds: this.lists.at(this.lists.intern(Int32Array.from(usedIds))),
        }) - 1,
      )
    }
    const unreached: number[] = []
    for (let position = 0; position < anyGroup.length; position++) {
      if (!anyGroup[position]) {
        unreached.push(position)
      }
    }
    const exactAt = await this.readExact(reading, unreached)
    for (const position of unreached) {
      this.unreached.push({
        id: exactAt(position),
        listed: read.get(classAt(position))?.length === 0,
      })
    }
    const declarationIds = declarations.map(position => {
      const ids = read.get(classAt(position)) ?? []
      return ids.length ? arrayUniq(ids) : [exactAt(position)]
    })
    for (const entry of declarationIds.flat()) {
      this.declared.push(entry)
    }
    return { groups: groupIds, declarations: declarationIds, uses: asks }
  }

  async finish(): Promise<LockfileEncoding> {
    const groups = this.groups
    const usual = this.chooseUsual(
      this.exact ? await this.readingRanks() : undefined,
    )
    const classOf = this.exact
      ? await this.resolvedClasses(usual)
      : identity(this.keys.size)
    const targetsOf = (id: number) =>
      [...this.keys.at(id).subarray(1)].map(ref => {
        const target = ref < 0 ? ~ref : usual.get(ref)
        if (target === undefined) {
          throw new Error(`No group reaches package or member ${ref}`)
        }
        return target
      })

    const dependencyOfClass = new Map<number, number>()
    const representatives: { id: number; targets: number[] }[] = []
    const pending: number[] = []
    for (const list of new Set(groups.map(({ reachedList }) => reachedList))) {
      for (const id of this.lists.at(list)) {
        pending.push(id)
      }
    }
    for (const { id } of this.unreached) {
      pending.push(id)
    }
    for (const id of this.declared) {
      pending.push(id)
    }
    for (let id = pending.pop(); id !== undefined; id = pending.pop()) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const found = at(classOf, id)
      if (dependencyOfClass.has(found)) {
        continue
      }
      const targets = targetsOf(id)
      dependencyOfClass.set(found, representatives.push({ id, targets }) - 1)
      for (const entry of targets) {
        pending.push(entry)
      }
    }
    const dependencyAt = (id: number) => {
      const dependency = dependencyOfClass.get(at(classOf, id))
      if (dependency === undefined) {
        throw new Error(`Dependency id ${id} is not reached`)
      }
      return dependency
    }
    const contents = new Int32Array(representatives.length)
    const dependsOn: Int32Array[] = []
    for (const [dependency, { id, targets }] of representatives.entries()) {
      contents[dependency] = at(this.keys.at(id), 0)
      dependsOn.push(Int32Array.from(sortedUniq(targets.map(dependencyAt))))
    }
    const encodedGroups = groups.map(({ direct, usedLabels, usedIds }) => {
      const replacements: [number, number][] = []
      for (let index = 0; index < usedLabels.length; index++) {
        const label = at(usedLabels, index)
        const from = usual.get(label)
        if (from === undefined) {
          throw new Error(`No group reaches package or member ${label}`)
        }
        const pair: [number, number] = [
          dependencyAt(from),
          dependencyAt(at(usedIds, index)),
        ]
        if (pair[0] !== pair[1]) {
          replacements.push(pair)
        }
      }
      return {
        direct: arrayUniq(direct.map(dependencyAt)),
        replacements: replacements.sort((a, b) => a[0] - b[0]),
      }
    })
    const readAlike = await this.readAlike(
      groups,
      encodedGroups,
      dependsOn,
      dependencyAt,
    )
    const unreached: number[] = []
    for (const { id, listed } of this.unreached) {
      const dependency = dependencyAt(id)
      if (listed || !(await readAlike(dependency))) {
        unreached.push(dependency)
      }
    }
    return {
      contents,
      dependsOn,
      dependencyOf: Int32Array.from(classOf, (found, id) =>
        dependencyOfClass.has(found) ? dependencyAt(id) : -1,
      ),
      groups: encodedGroups,
      unreached: arrayUniq(unreached),
    }
  }

  private async readAlike(
    groups: readonly Group[],
    encoded: readonly { replacements: [number, number][] }[],
    dependsOn: readonly Int32Array[],
    dependencyAt: (id: number) => number,
  ): Promise<(dependency: number) => Promise<boolean>> {
    if (!this.unreached.length) {
      return async () => false
    }
    const froms = new Map<string, ReadonlySet<number>>()
    const readings = new Map<number, Set<ReadonlySet<number>>>()
    for (const [index, { reached }] of groups.entries()) {
      const group = encoded[index]
      if (!group) {
        throw new Error(`No encoded group ${index}`)
      }
      const { replacements } = group
      const key = replacements.map(([from]) => from).join()
      let from = froms.get(key)
      if (!from) {
        from = new Set(replacements.map(([from]) => from))
        froms.set(key, from)
      }
      for (const id of reached) {
        if (shouldYieldEventLoop()) {
          await yieldEventLoop()
        }
        const dependency = dependencyAt(id)
        let sets = readings.get(dependency)
        if (!sets) {
          sets = new Set()
          readings.set(dependency, sets)
        }
        sets.add(from)
      }
    }
    const ancestors = new Map<ReadonlySet<number>, Uint8Array>()
    let parents: number[][] | undefined
    const ancestorsOf = async (from: ReadonlySet<number>) => {
      let marked = ancestors.get(from)
      if (marked) {
        return marked
      }
      if (!parents) {
        const reverse: number[][] = dependsOn.map(() => [])
        for (const [node, targets] of dependsOn.entries()) {
          if (shouldYieldEventLoop()) {
            await yieldEventLoop()
          }
          for (const target of targets) {
            reverse[target]?.push(node)
          }
        }
        parents = reverse
      }
      const found = new Uint8Array(dependsOn.length)
      const pending = [...from]
      for (let next = pending.pop(); next !== undefined; next = pending.pop()) {
        if (shouldYieldEventLoop()) {
          await yieldEventLoop()
        }
        if (!found[next]) {
          found[next] = 1
          for (const parent of parents[next] ?? []) {
            pending.push(parent)
          }
        }
      }
      ancestors.set(from, found)
      marked = found
      return marked
    }
    return async dependency => {
      for (const from of readings.get(dependency) ?? []) {
        if (!from.size || !(await ancestorsOf(from))[dependency]) {
          return true
        }
      }
      return false
    }
  }

  // Readings that share a rank are alike.
  private chooseUsual(rank: Int32Array | undefined): Map<number, number> {
    const classOf = rank ?? identity(this.keys.size)
    const compare = rank
      ? (a: number, b: number) => at(rank, a) - at(rank, b)
      : (a: number, b: number) => this.compareFirst(a, b)
    const count = new Map<number, number>()
    const representative = new Map<number, number>()
    for (const { reached } of this.groups) {
      for (const found of new Set(Array.from(reached, id => at(classOf, id)))) {
        count.set(found, (count.get(found) ?? 0) + 1)
      }
      for (const id of reached) {
        const found = at(classOf, id)
        if (!representative.has(found)) {
          representative.set(found, id)
        }
      }
    }
    const usual = new Map<number, number>()
    for (const [found, id] of representative) {
      const label = this.labelOf(id)
      const best = usual.get(label)
      const times = count.get(found) ?? 0
      const bestTimes =
        best === undefined ? -1 : (count.get(at(classOf, best)) ?? 0)
      if (
        best === undefined ||
        times > bestTimes ||
        (times === bestTimes && compare(id, best) < 0)
      ) {
        usual.set(label, id)
      }
    }
    return usual
  }

  // §5's tie order: a ref to a package or member sorts before any exact ref.
  private async readingRanks(): Promise<Int32Array> {
    const { labelRank, contentRank } = this.ranks()
    const edges = new RankableEdges()
    for (let id = 0; id < this.keys.size; id++) {
      const key = this.keys.at(id)
      for (let slot = 1; slot < key.length; slot++) {
        const ref = at(key, slot)
        edges.target(ref >= 0 ? ~at(labelRank, ref) : ~ref)
      }
      edges.endList(false)
      edges.endNode()
    }
    return await rankInOrder({
      size: this.keys.size,
      ...edges.arrays(),
      compareFirst: (a, b) => this.compareFirst(a, b, labelRank, contentRank),
    })
  }

  private rankCache:
    | { labelRank: Int32Array; contentRank: Int32Array }
    | undefined

  private ranks(): { labelRank: Int32Array; contentRank: Int32Array } {
    if (this.rankCache) {
      return this.rankCache
    }
    const contents = new Set<number>()
    const labels = new Set<number>()
    for (let id = 0; id < this.keys.size; id++) {
      const key = this.keys.at(id)
      contents.add(at(key, 0))
      labels.add(this.labelOf(id))
      for (let slot = 1; slot < key.length; slot++) {
        const ref = at(key, slot)
        labels.add(ref >= 0 ? ref : this.labelOf(~ref))
      }
    }
    const byLabel = [...labels].sort((a, b) => this.order.compareLabels(a, b))
    const labelRank = new Int32Array(
      byLabel.reduce((most, label) => Math.max(most, label + 1), 0),
    )
    byLabel.forEach((label, index) => {
      labelRank[label] = index
    })
    const byContent = [...contents].sort(
      (a, b) =>
        at(labelRank, this.order.labelOf(a)) -
          at(labelRank, this.order.labelOf(b)) ||
        this.order.compareContents(a, b),
    )
    const contentRank = new Int32Array(
      byContent.reduce((most, content) => Math.max(most, content + 1), 0),
    )
    byContent.forEach((content, index) => {
      contentRank[content] = index
    })
    this.rankCache = { labelRank, contentRank }
    return this.rankCache
  }

  private compareFirst(
    a: number,
    b: number,
    labelRank = this.ranks().labelRank,
    contentRank = this.ranks().contentRank,
  ): number {
    return (
      at(labelRank, this.labelOf(a)) - at(labelRank, this.labelOf(b)) ||
      compareLists(
        this.childLabels(a, labelRank),
        this.childLabels(b, labelRank),
        (x, y) => x - y,
      ) ||
      at(contentRank, at(this.keys.at(a), 0)) -
        at(contentRank, at(this.keys.at(b), 0))
    )
  }

  private readonly childLabelsOf: number[][] = []

  private childLabels(id: number, labelRank: Int32Array): number[] {
    let labels = this.childLabelsOf[id]
    if (!labels) {
      labels = sortedUniq(
        Array.from(this.keys.at(id).subarray(1), ref =>
          at(labelRank, ref >= 0 ? ref : this.labelOf(~ref)),
        ),
      )
      this.childLabelsOf[id] = labels
    }
    return labels
  }

  private async resolvedClasses(
    usual: ReadonlyMap<number, number>,
  ): Promise<Int32Array> {
    const edges = new RankableEdges()
    for (let id = 0; id < this.keys.size; id++) {
      for (const ref of this.keys.at(id).subarray(1)) {
        const target = ref < 0 ? ~ref : usual.get(ref)
        if (target === undefined) {
          throw new Error(`No group reaches package or member ${ref}`)
        }
        edges.target(target)
      }
      edges.endList(false)
      edges.endNode()
    }
    return await rankInOrder({
      size: this.keys.size,
      ...edges.arrays(),
      compareFirst: (a, b) => at(this.keys.at(a), 0) - at(this.keys.at(b), 0),
    })
  }

  // A package or member the group reaches as two dependencies gets exact
  // refs.
  private async readGroup(
    reading: MemberReading,
    reached: readonly number[],
  ): Promise<(position: number) => number> {
    const plainIds = Int32Array.from(reached, position =>
      reading.plainId(position, key => this.keys.intern(key)),
    )
    if (!labelsTwice(reached, reading, plainIds).size) {
      const idOf = new Map<number, number>()
      for (const [index, position] of reached.entries()) {
        idOf.set(position, at(plainIds, index))
      }
      return position => {
        const id = idOf.get(position)
        if (id === undefined) {
          throw new Error(`Position ${position} is not reached`)
        }
        return id
      }
    }
    const alike = await reading.alike()
    const twice = labelsTwice(
      reached,
      reading,
      Int32Array.from(reached, position => at(alike, position)),
    )
    const slotOf = new Map<number, number>()
    const representatives: number[] = []
    for (const position of reached) {
      const found = at(alike, position)
      if (!slotOf.has(found)) {
        slotOf.set(found, representatives.push(position) - 1)
      }
    }
    const slot = (position: number) => {
      const found = slotOf.get(at(alike, position))
      if (found === undefined) {
        throw new Error(`Position ${position} is not reached`)
      }
      return found
    }
    const edges = representatives.map(position =>
      Array.from(reading.childrenOf(position))
        .filter(child => twice.has(reading.labelAt(child)))
        .map(slot),
    )
    const idOf = new Int32Array(representatives.length)
    await this.internComponents(
      edges,
      index =>
        reading.key(at(representatives, index), (child, label) =>
          twice.has(label) ? ~at(idOf, slot(child)) : label,
        ),
      (index, id) => {
        idOf[index] = id
      },
    )
    return position => at(idOf, slot(position))
  }

  private async readExact(
    reading: MemberReading,
    starts: readonly number[],
  ): Promise<(position: number) => number> {
    const positions = await reading.reach(starts)
    const local = new Map<number, number>()
    for (const [index, position] of positions.entries()) {
      local.set(position, index)
    }
    const indexOf = (position: number) => {
      const index = local.get(position)
      if (index === undefined) {
        throw new Error(`Position ${position} is not read exactly`)
      }
      return index
    }
    const edges = positions.map(position =>
      Array.from(reading.childrenOf(position), indexOf),
    )
    const idOf = new Int32Array(positions.length)
    await this.internComponents(
      edges,
      index =>
        reading.key(at(positions, index), child => ~at(idOf, indexOf(child))),
      (index, id) => {
        idOf[index] = id
      },
    )
    return position => at(idOf, indexOf(position))
  }

  // A cycle's ids are numbered apart, then their keys filled in; finish finds
  // alike ones again.
  private async internComponents(
    edges: readonly (readonly number[])[],
    keyOf: (node: number) => Key,
    assign: (node: number, id: number) => void,
  ): Promise<void> {
    const keyWithRefs = (node: number) => {
      const key = keyOf(node)
      if (key.subarray(1).some(ref => ref < 0)) {
        this.exact = true
      }
      return key
    }
    await forEachStronglyConnected(edges, members => {
      const [only] = members
      if (
        members.length === 1 &&
        only !== undefined &&
        !(edges[only]?.includes(only) ?? false)
      ) {
        assign(only, this.keys.intern(keyWithRefs(only)))
        return
      }
      const ids = members.map(node => {
        const id = this.keys.add(Int32Array.of(-1))
        assign(node, id)
        return id
      })
      for (const [index, node] of members.entries()) {
        this.keys.replace(at(ids, index), keyWithRefs(node))
      }
    })
  }

  private labelOf(id: number): number {
    return this.order.labelOf(at(this.keys.at(id), 0))
  }
}

class MemberReading {
  private readonly stamp: Uint32Array
  // The same in every group of the member.
  private readonly plainIds: Int32Array
  private turn = 0

  constructor(
    private readonly graph: LockfileGraph,
    private readonly order: LockfileOrder,
  ) {
    this.stamp = new Uint32Array(graph.contents.length)
    this.plainIds = new Int32Array(graph.contents.length).fill(-1)
  }

  plainId(position: number, intern: (key: Key) => number): number {
    let id = at(this.plainIds, position)
    if (id < 0) {
      id = intern(this.plainKey(position))
      this.plainIds[position] = id
    }
    return id
  }

  labelAt(position: number): number {
    return this.order.labelOf(at(this.graph.contents, position))
  }

  private alikeClasses: Promise<Int32Array> | undefined

  alike(): Promise<Int32Array> {
    const { contents, childStart, children } = this.graph
    this.alikeClasses ??= rankInOrder({
      size: contents.length,
      compareFirst: (a, b) => at(contents, a) - at(contents, b),
      listsAt: Int32Array.from(
        { length: contents.length + 1 },
        (_, node) => node,
      ),
      ordered: new Uint8Array(contents.length),
      targetsAt: childStart,
      targets: children,
    })
    return this.alikeClasses
  }

  childrenOf(position: number): Int32Array {
    return this.graph.children.subarray(
      at(this.graph.childStart, position),
      at(this.graph.childStart, position + 1),
    )
  }

  async reach(starts: readonly number[]): Promise<number[]> {
    const turn = ++this.turn
    const reached: number[] = []
    const pending = [...starts]
    for (
      let position = pending.pop();
      position !== undefined;
      position = pending.pop()
    ) {
      if (this.stamp[position] === turn) {
        continue
      }
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      this.stamp[position] = turn
      reached.push(position)
      for (const child of this.childrenOf(position)) {
        pending.push(child)
      }
    }
    return reached
  }

  key(position: number, refOf: (child: number, label: number) => number): Key {
    const refs: number[] = []
    for (const child of this.childrenOf(position)) {
      refs.push(refOf(child, this.labelAt(child)))
    }
    return keyOf(at(this.graph.contents, position), refs)
  }

  plainKey(position: number): Key {
    return this.key(position, (_, label) => label)
  }
}

function keyOf(content: number, refs: readonly number[]): Key {
  const key = new Int32Array(refs.length + 1)
  key.set(refs, 1)
  key.subarray(1).sort()
  let length = 1
  for (let index = 1; index < key.length; index++) {
    if (length === 1 || key[length - 1] !== key[index]) {
      key[length++] = key[index] ?? 0
    }
  }
  key[0] = content
  return length === key.length ? key : key.slice(0, length)
}

function labelsTwice(
  reached: readonly number[],
  reading: MemberReading,
  classes: Int32Array,
): Set<number> {
  const first = new Map<number, number>()
  const twice = new Set<number>()
  for (const [index, position] of reached.entries()) {
    const label = reading.labelAt(position)
    const id = at(classes, index)
    const before = first.get(label)
    if (before === undefined) {
      first.set(label, id)
    } else if (before !== id) {
      twice.add(label)
    }
  }
  return twice
}

function identity(size: number): Int32Array {
  return Int32Array.from({ length: size }, (_, id) => id)
}

function compareLists(
  a: readonly number[],
  b: readonly number[],
  compare: (x: number, y: number) => number,
): number {
  for (let index = 0; index < Math.min(a.length, b.length); index++) {
    const order = compare(at(a, index), at(b, index))
    if (order) {
      return order
    }
  }
  return a.length - b.length
}

function at(values: ArrayLike<number>, index: number): number {
  const value = values[index]
  if (value === undefined) {
    throw new Error(`No entry ${index}`)
  }
  return value
}
