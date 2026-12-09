import { shouldYieldEventLoop, yieldEventLoop } from './yield.js'
import { IntColumn } from './int-column.js'

export type RankableNodes = {
  readonly size: number
  // The first round's order (§6): kind, then identity fields.
  compareFirst(a: number, b: number): number
  // Node n's edge lists are lists listsAt[n] to listsAt[n + 1] - 1, and list
  // l's targets are targets[targetsAt[l]] to targets[targetsAt[l + 1] - 1].
  readonly listsAt: Int32Array
  readonly ordered: Uint8Array
  readonly targetsAt: Int32Array
  // A node being ranked, or the complement of a fixed value, which ranks
  // before every ranked node.
  readonly targets: Int32Array
}

const FIXED = 1
const RANKED = 2 ** 31 + 1

/**
 * §6's rank: the first round sorts by `compareFirst`; each later round keeps
 * the previous order and splits a class by its edges' distinct target ranks,
 * ordered edges in order and sets sorted. A node's rank is the position of its
 * class's first node, so alike nodes share one.
 *
 * A round compares only the nodes with a target in a part split off in the
 * round before, against one node of the rest, and a split requeues the
 * dependents of every part but the largest. Parts of one class were alike
 * before it split, so a class the largest part's dependents form splits no
 * differently, and each node is requeued O(log n) times.
 */
export async function rankInOrder(nodes: RankableNodes): Promise<Int32Array> {
  const { size, listsAt, ordered, targetsAt, targets } = nodes
  const classOf = new Int32Array(size)
  const classAt = new Int32Array(size)
  const classSize = new Int32Array(size)
  // Each class's members are members[memberFrom] to the class's size later,
  // in no order; a member compared this round is in the slice's tail.
  const memberFrom = new Int32Array(size)
  const members = new Int32Array(size)
  const memberAt = new Int32Array(size)
  for (let node = 0; node < size; node++) {
    members[node] = node
  }
  members.sort((a, b) => nodes.compareFirst(a, b) || a - b)
  let classes = 0
  let requeued = new IntColumn()
  for (let at = 0; at < size; ) {
    let next = at + 1
    while (
      next < size &&
      nodes.compareFirst(members[at] ?? 0, members[next] ?? 0) === 0
    ) {
      next++
    }
    const id = classes++
    classAt[id] = at
    classSize[id] = next - at
    memberFrom[id] = at
    for (let member = at; member < next; member++) {
      const node = members[member] ?? 0
      classOf[node] = id
      memberAt[node] = member
      requeued.push(node)
    }
    at = next
  }
  const dependents = await dependentsOf(nodes)
  const valueOf = (target: number) =>
    target < 0 ? FIXED + ~target : RANKED + (classAt[classOf[target] ?? 0] ?? 0)
  const compared = new Uint8Array(size)
  const comparedCount = new Int32Array(size)
  let first = true
  while (requeued.length) {
    const dirty: number[] = []
    const compare = (node: number) => {
      const id = classOf[node] ?? 0
      const count = classSize[id] ?? 0
      if (compared[node] || count < 2) {
        return
      }
      compared[node] = 1
      const already = comparedCount[id] ?? 0
      if (!already) {
        dirty.push(id)
      }
      comparedCount[id] = already + 1
      const tail = (memberFrom[id] ?? 0) + count - already - 1
      const other = members[tail] ?? 0
      const at = memberAt[node] ?? 0
      members[at] = other
      memberAt[other] = at
      members[tail] = node
      memberAt[node] = tail
    }
    for (let at = 0; at < requeued.length; at++) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const node = requeued.at(at)
      if (first) {
        compare(node)
        continue
      }
      const from = dependents.start[node] ?? 0
      const to = dependents.start[node + 1] ?? 0
      for (let edge = from; edge < to; edge++) {
        compare(dependents.of[edge] ?? 0)
      }
    }
    first = false
    const splits: Split[] = []
    for (const id of dirty) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      splits.push(splitOf(id))
    }
    requeued = new IntColumn()
    for (const split of splits) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      apply(split)
    }
  }
  const rank = new Int32Array(size)
  for (let node = 0; node < size; node++) {
    rank[node] = classAt[classOf[node] ?? 0] ?? 0
  }
  return rank

  type Split = {
    id: number
    // The compared members by part, the parts in order.
    parts: number[][]
    // The part of the members not compared, or -1 when all were.
    rest: number
  }

  function splitOf(id: number): Split {
    const count = classSize[id] ?? 0
    const touched = comparedCount[id] ?? 0
    const from = memberFrom[id] ?? 0
    const untouched = count - touched
    // The compared members, then one member of the rest.
    const keyed = touched + (untouched ? 1 : 0)
    const nodeOf = (at: number) =>
      at < touched
        ? (members[from + untouched + at] ?? 0)
        : (members[from] ?? 0)
    const keyAt = new Int32Array(keyed + 1)
    for (let at = 0; at < keyed; at++) {
      const node = nodeOf(at)
      const firstList = listsAt[node] ?? 0
      const lastList = listsAt[node + 1] ?? 0
      keyAt[at + 1] =
        (keyAt[at] ?? 0) +
        (targetsAt[lastList] ?? 0) -
        (targetsAt[firstList] ?? 0) +
        lastList -
        firstList
    }
    const keys = new Float64Array(keyAt[keyed] ?? 0)
    const keyEnd = new Int32Array(keyed)
    for (let at = 0; at < keyed; at++) {
      const node = nodeOf(at)
      let write = keyAt[at] ?? 0
      const lastList = listsAt[node + 1] ?? 0
      for (let list = listsAt[node] ?? 0; list < lastList; list++) {
        const start = write
        const lastTarget = targetsAt[list + 1] ?? 0
        for (let t = targetsAt[list] ?? 0; t < lastTarget; t++) {
          keys[write++] = valueOf(targets[t] ?? 0)
        }
        write = ordered[list]
          ? distinctInOrder(keys, start, write)
          : distinctSorted(keys, start, write)
        keys[write++] = 0
      }
      keyEnd[at] = write
    }
    const compareKeys = (x: number, y: number) => {
      const left = keyAt[x] ?? 0
      const right = keyAt[y] ?? 0
      const leftEnd = keyEnd[x] ?? 0
      const rightEnd = keyEnd[y] ?? 0
      for (let at = 0; left + at < leftEnd && right + at < rightEnd; at++) {
        const difference = (keys[left + at] ?? 0) - (keys[right + at] ?? 0)
        if (difference) {
          return difference
        }
      }
      return leftEnd - left - (rightEnd - right)
    }
    const sorted = new Int32Array(keyed)
    for (let at = 0; at < keyed; at++) {
      sorted[at] = at
    }
    sorted.sort((x, y) => compareKeys(x, y) || x - y)
    const parts: number[][] = []
    let rest = -1
    for (let at = 0; at < keyed; at++) {
      const position = sorted[at] ?? 0
      if (!at || compareKeys(position, sorted[at - 1] ?? 0) !== 0) {
        parts.push([])
      }
      if (position === touched) {
        rest = parts.length - 1
      } else {
        parts[parts.length - 1]?.push(nodeOf(position))
      }
    }
    return { id, parts, rest }
  }

  function apply({ id, parts, rest }: Split): void {
    const from = memberFrom[id] ?? 0
    const untouched = (classSize[id] ?? 0) - (comparedCount[id] ?? 0)
    for (const part of parts) {
      for (const node of part) {
        compared[node] = 0
      }
    }
    comparedCount[id] = 0
    if (parts.length < 2) {
      return
    }
    const kept = Math.max(rest, 0)
    const sizes = parts.map(
      (part, at) => part.length + (at === rest ? untouched : 0),
    )
    let largest = 0
    for (const [at, partSize] of sizes.entries()) {
      if (partSize > (sizes[largest] ?? 0)) {
        largest = at
      }
    }
    // The kept part first in the slice, its untouched members in place.
    let member = from + (kept === rest ? untouched : 0)
    const place = (node: number) => {
      members[member] = node
      memberAt[node] = member++
    }
    for (const node of parts[kept] ?? []) {
      place(node)
    }
    let position = classAt[id] ?? 0
    for (const [at, part] of parts.entries()) {
      const partSize = sizes[at] ?? 0
      if (at === kept) {
        classAt[id] = position
        classSize[id] = partSize
      } else {
        const created = classes++
        classAt[created] = position
        classSize[created] = partSize
        memberFrom[created] = member
        for (const node of part) {
          classOf[node] = created
          place(node)
        }
      }
      position += partSize
    }
    for (const [at, part] of parts.entries()) {
      if (at === largest) {
        continue
      }
      if (at === kept) {
        for (let index = 0; index < (sizes[at] ?? 0); index++) {
          requeued.push(members[from + index] ?? 0)
        }
      } else {
        for (const node of part) {
          requeued.push(node)
        }
      }
    }
  }
}

// Alike targets are one node once refinement ends, so a list keeps each value
// once: the first in an ordered list, a set sorted.
function distinctInOrder(keys: Float64Array, from: number, to: number): number {
  let write = from
  if (to - from > 16) {
    const seen = new Set<number>()
    for (let at = from; at < to; at++) {
      const value = keys[at] ?? 0
      if (!seen.has(value)) {
        seen.add(value)
        keys[write++] = value
      }
    }
    return write
  }
  for (let at = from; at < to; at++) {
    const value = keys[at] ?? 0
    let repeat = false
    for (let before = from; before < write; before++) {
      if (keys[before] === value) {
        repeat = true
        break
      }
    }
    if (!repeat) {
      keys[write++] = value
    }
  }
  return write
}

function distinctSorted(keys: Float64Array, from: number, to: number): number {
  keys.subarray(from, to).sort()
  let write = from
  for (let at = from; at < to; at++) {
    if (write === from || keys[write - 1] !== keys[at]) {
      keys[write++] = keys[at] ?? 0
    }
  }
  return write
}

// The ranked nodes with an edge to each, as compressed rows.
async function dependentsOf(
  nodes: RankableNodes,
): Promise<{ start: Int32Array; of: Int32Array }> {
  const { size, listsAt, targetsAt, targets } = nodes
  const start = new Int32Array(size + 1)
  const forEachTarget = async (
    visit: (node: number, target: number) => void,
  ) => {
    for (let node = 0; node < size; node++) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const from = targetsAt[listsAt[node] ?? 0] ?? 0
      const to = targetsAt[listsAt[node + 1] ?? 0] ?? 0
      for (let at = from; at < to; at++) {
        const target = targets[at] ?? 0
        if (target >= size) {
          throw new Error(`No node ${target} to rank`)
        }
        if (target >= 0) {
          visit(node, target)
        }
      }
    }
  }
  await forEachTarget((_, target) => {
    start[target + 1] = (start[target + 1] ?? 0) + 1
  })
  for (let node = 0; node < size; node++) {
    start[node + 1] = (start[node + 1] ?? 0) + (start[node] ?? 0)
  }
  const of = new Int32Array(start[size] ?? 0)
  const filled = start.slice(0, size)
  await forEachTarget((node, target) => {
    const at = filled[target] ?? 0
    of[at] = node
    filled[target] = at + 1
  })
  return { start, of }
}

/** Collects RankableNodes' edge arrays, node by node and list by list. */
export class RankableEdges {
  private readonly listsAt = new IntColumn()
  private readonly ordered = new IntColumn()
  private readonly targetsAt = new IntColumn()
  private readonly targets = new IntColumn()

  constructor() {
    this.listsAt.push(0)
    this.targetsAt.push(0)
  }

  list(ordered: boolean, targets: Iterable<number>): void {
    for (const target of targets) {
      this.target(target)
    }
    this.endList(ordered)
  }

  target(target: number): void {
    this.targets.push(target)
  }

  endList(ordered: boolean): void {
    this.ordered.push(ordered ? 1 : 0)
    this.targetsAt.push(this.targets.length)
  }

  endNode(): void {
    this.listsAt.push(this.ordered.length)
  }

  arrays(): Pick<
    RankableNodes,
    'listsAt' | 'ordered' | 'targetsAt' | 'targets'
  > {
    return {
      listsAt: this.listsAt.view(0, this.listsAt.length),
      ordered: Uint8Array.from(this.ordered.view(0, this.ordered.length)),
      targetsAt: this.targetsAt.view(0, this.targetsAt.length),
      targets: this.targets.view(0, this.targets.length),
    }
  }
}
