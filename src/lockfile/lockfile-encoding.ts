import { arrayUniq, sortedUniq } from '../util/arrays.js'
import { IntListIndex } from '../util/int-list-index.js'
import { shouldYieldEventLoop, yieldEventLoop } from '../util/yield.js'
import { RankableEdges, rankInOrder } from '../util/refine-in-order.js'
import { adjacencyOf, forEachStronglyConnected } from '../util/sharing.js'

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
  private readonly unreached: {
    id: number
    listed: boolean
    member: number
  }[] = []
  private readonly memberGroups: number[][] = []
  private readonly declared: number[] = []
  private exact = false
  private readonly marks = new LabelMarks()
  private readonly idMarks = new Marks()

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
    const declared = read.size > 0
    const groupIds: number[] = []
    const asks: number[][] = []
    // A position's slot is only trusted where `reached` holds it there, so
    // groups need not clear it.
    const slotIn = new Int32Array(graph.contents.length)
    const { childStart, children } = graph
    for (const { direct, reached } of groupsReached) {
      const ids = await this.readGroup(reading, reached)
      const marks = this.marks.next(reading.labelCount)
      const seenIds = this.idMarks.next(this.keys.size)
      const labels: number[] = []
      const reachedIds = new Int32Array(reached.length)
      let distinct = 0
      for (let slot = 0; slot < reached.length; slot++) {
        const position = at(reached, slot)
        const label = reading.labelAt(position)
        const id = at(ids, slot)
        slotIn[position] = slot
        if (!seenIds.has(id)) {
          seenIds.add(id)
          reachedIds[distinct++] = id
        }
        if (!marks.seen(label)) {
          marks.see(label, id)
          labels.push(label)
        } else if (marks.idOf(label) !== id) {
          marks.markTwice(label)
        }
        const from = at(childStart, position)
        const end = at(childStart, position + 1)
        for (let edge = from; edge < end; edge++) {
          marks.markThrough(reading.labelAt(at(children, edge)))
        }
        if (declared) {
          read.get(classAt(position))?.push(id)
        }
      }
      const slotOf = (position: number) => {
        const slot = slotIn[position] ?? -1
        return slot >= 0 && reached[slot] === position ? slot : -1
      }
      const idAt = (position: number) => {
        const slot = slotOf(position)
        if (slot < 0) {
          throw new Error(`Position ${position} is not reached`)
        }
        return at(ids, slot)
      }
      asks.push(
        asked.map(position => {
          const slot = slotOf(position)
          return slot < 0 ? -1 : at(ids, slot)
        }),
      )
      const usedLabels: number[] = []
      const usedIds: number[] = []
      for (const label of labels) {
        if (!marks.isTwice(label) && marks.isThrough(label)) {
          usedLabels.push(label)
          usedIds.push(marks.idOf(label))
        }
      }
      const reachedList = this.lists.intern(reachedIds.subarray(0, distinct))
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
    const member = this.memberGroups.push(groupIds) - 1
    for (const position of unreached) {
      this.unreached.push({
        id: exactAt(position),
        listed: read.get(classAt(position))?.length === 0,
        member,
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
    const targetsOf = (id: number) => {
      const key = this.keys.at(id)
      const targets = new Array<number>(key.length - 1)
      for (let slot = 1; slot < key.length; slot++) {
        targets[slot - 1] = targetOf(at(key, slot), usual)
      }
      return targets
    }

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
    // A listed declaration's dependency may still be one a group of its
    // member reaches, read with a replacement below it; the document then
    // reads the declaration through that group (§5).
    const reachedBy = new Map<number, Set<number>>()
    const reachedByMember = (member: number) => {
      let reached = reachedBy.get(member)
      if (!reached) {
        reached = new Set()
        for (const list of new Set(
          (this.memberGroups[member] ?? []).map(
            group => groups[group]?.reached,
          ),
        )) {
          for (const id of list ?? []) {
            reached.add(dependencyAt(id))
          }
        }
        reachedBy.set(member, reached)
      }
      return reached
    }
    const unreached: number[] = []
    for (const { id, listed, member } of this.unreached) {
      const dependency = dependencyAt(id)
      if (
        (listed && !reachedByMember(member).has(dependency)) ||
        !(await readAlike(dependency))
      ) {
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
    // Classes are ids or ranks, both below the number of keys.
    const size = this.keys.size
    const count = new Int32Array(size)
    const counted = new Uint32Array(size)
    const representatives: number[] = []
    for (const [index, { reached }] of this.groups.entries()) {
      for (const id of reached) {
        const found = at(classOf, id)
        if (counted[found] !== index + 1) {
          counted[found] = index + 1
          if (!count[found]) {
            representatives.push(id)
          }
          count[found] = at(count, found) + 1
        }
      }
    }
    const usual = new Map<number, number>()
    for (const id of representatives) {
      const found = at(classOf, id)
      const label = this.labelOf(id)
      const best = usual.get(label)
      const times = at(count, found)
      const bestTimes = best === undefined ? -1 : at(count, at(classOf, best))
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
      const key = this.keys.at(id)
      for (let slot = 1; slot < key.length; slot++) {
        edges.target(targetOf(at(key, slot), usual))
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
  // refs. The ids are in the order of `reached`.
  private async readGroup(
    reading: MemberReading,
    reached: readonly number[],
  ): Promise<Int32Array> {
    const plainIds = new Int32Array(reached.length)
    const intern = (key: Key) => this.keys.intern(key)
    for (let slot = 0; slot < reached.length; slot++) {
      plainIds[slot] = reading.plainId(at(reached, slot), intern)
    }
    if (!this.labelsTwice(reached, reading, plainIds).size) {
      return plainIds
    }
    const alike = await reading.alike()
    const twice = this.labelsTwice(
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
    return Int32Array.from(reached, position => at(idOf, slot(position)))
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

  private labelsTwice(
    reached: readonly number[],
    reading: MemberReading,
    classes: Int32Array,
  ): Set<number> {
    const marks = this.marks.next(reading.labelCount)
    const twice = new Set<number>()
    for (let index = 0; index < reached.length; index++) {
      const label = reading.labelAt(at(reached, index))
      const id = at(classes, index)
      if (!marks.seen(label)) {
        marks.see(label, id)
      } else if (marks.idOf(label) !== id) {
        twice.add(label)
      }
    }
    return twice
  }
}

// Starting a pass clears the last one's marks, so a pass must not await.
class Marks {
  private stamps = new Uint32Array(0)
  private turn = 0

  next(size: number): this {
    if (size > this.stamps.length) {
      this.stamps = new Uint32Array(Math.max(size, this.stamps.length * 2))
    }
    this.turn++
    return this
  }

  has(index: number): boolean {
    return this.stamps[index] === this.turn
  }

  add(index: number): void {
    this.stamps[index] = this.turn
  }
}

class LabelMarks {
  private readonly seenLabels = new Marks()
  private readonly through = new Marks()
  private ids = new Int32Array(0)

  next(labels: number): this {
    this.seenLabels.next(labels)
    this.through.next(labels)
    if (labels > this.ids.length) {
      this.ids = new Int32Array(Math.max(labels, this.ids.length * 2))
    }
    return this
  }

  seen(label: number): boolean {
    return this.seenLabels.has(label)
  }

  see(label: number, id: number): void {
    this.seenLabels.add(label)
    this.ids[label] = id
  }

  idOf(label: number): number {
    return at(this.ids, label)
  }

  // Ids are never negative.
  markTwice(label: number): void {
    this.ids[label] = -1
  }

  isTwice(label: number): boolean {
    return at(this.ids, label) < 0
  }

  markThrough(label: number): void {
    this.through.add(label)
  }

  isThrough(label: number): boolean {
    return this.through.has(label)
  }
}

class MemberReading {
  private readonly stamp: Uint32Array
  // The same in every group of the member.
  private readonly plainIds: Int32Array
  private turn = 0

  private readonly labels: Int32Array
  readonly labelCount: number

  constructor(
    private readonly graph: LockfileGraph,
    order: LockfileOrder,
  ) {
    const { contents } = graph
    this.stamp = new Uint32Array(contents.length)
    this.plainIds = new Int32Array(contents.length).fill(-1)
    this.labels = new Int32Array(contents.length)
    let top = -1
    for (let position = 0; position < contents.length; position++) {
      const label = order.labelOf(at(contents, position))
      this.labels[position] = label
      top = Math.max(top, label)
    }
    this.labelCount = top + 1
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
    return at(this.labels, position)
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
    const { childStart, children } = this.graph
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
      const from = at(childStart, position)
      const end = at(childStart, position + 1)
      for (let edge = from; edge < end; edge++) {
        pending.push(at(children, edge))
      }
    }
    return reached
  }

  key(position: number, refOf: (child: number, label: number) => number): Key {
    const { childStart, children } = this.graph
    const from = at(childStart, position)
    const key = new Int32Array(at(childStart, position + 1) - from + 1)
    for (let slot = 1; slot < key.length; slot++) {
      const child = at(children, from + slot - 1)
      key[slot] = refOf(child, this.labelAt(child))
    }
    return keyOf(at(this.graph.contents, position), key)
  }

  plainKey(position: number): Key {
    return this.key(position, (_, label) => label)
  }
}

// Sorts the refs from slot 1 on in place, and may return `key` itself.
function keyOf(content: number, key: Int32Array): Key {
  if (key.length > 16) {
    key.subarray(1).sort()
  } else {
    for (let slot = 2; slot < key.length; slot++) {
      const ref = at(key, slot)
      let into = slot
      for (; into > 1 && at(key, into - 1) > ref; into--) {
        key[into] = at(key, into - 1)
      }
      key[into] = ref
    }
  }
  let length = 1
  for (let index = 1; index < key.length; index++) {
    if (length === 1 || key[length - 1] !== key[index]) {
      key[length++] = key[index] ?? 0
    }
  }
  key[0] = content
  return length === key.length ? key : key.slice(0, length)
}

function targetOf(ref: number, usual: ReadonlyMap<number, number>): number {
  const target = ref < 0 ? ~ref : usual.get(ref)
  if (target === undefined) {
    throw new Error(`No group reaches package or member ${ref}`)
  }
  return target
}

function identity(size: number): Int32Array {
  const ids = new Int32Array(size)
  for (let id = 0; id < size; id++) {
    ids[id] = id
  }
  return ids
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
