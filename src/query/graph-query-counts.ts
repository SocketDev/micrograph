import { listOf, nextTag } from './graph-query-model.js'

import type { GraphQueryModel, GraphQueryWork } from './graph-query-model.js'

/**
 * How a walk may pass a cycle: `sccOnce` enters each strongly connected
 * component once and leaves it by any of its exits, so counts stay finite.
 */
export type GraphPathRestrictor = 'sccOnce'

export type GraphCount = number | bigint

// Exact past 2^53: a sum that would leave the doubles' exact range is redone
// in big integers.
export function addCounts(a: GraphCount, b: GraphCount): GraphCount {
  if (typeof a === 'number' && typeof b === 'number') {
    const sum = a + b
    if (sum <= Number.MAX_SAFE_INTEGER) {
      return sum
    }
  }
  return BigInt(a) + BigInt(b)
}

export function isZero(count: GraphCount): boolean {
  return count === 0 || count === 0n
}

/** Per node, its count: doubles while exact, with the larger ones aside. */
class Counts {
  readonly small: Float64Array
  private readonly large: bigint[] = []

  constructor(size: number) {
    this.small = new Float64Array(size)
  }

  get(node: number): GraphCount {
    const value = this.small[node] ?? 0
    return value < 0 ? (this.large[node] ?? 0n) : value
  }

  set(node: number, count: GraphCount): void {
    if (typeof count === 'number') {
      this.small[node] = count
    } else {
      this.small[node] = -1
      this.large[node] = count
    }
  }
}

/** Each walk identity's count of paths to the targets, for those with any. */
export type GraphIdentityCounts = {
  readonly identities: Int32Array
  count(identity: number): GraphCount
}

type TarjanMarks = {
  readonly index: Uint32Array
  readonly low: Uint32Array
  readonly tag: Uint32Array
  readonly onStack: Uint32Array
}

type Region = {
  readonly inside: (node: number) => boolean
  readonly children: (node: number, emit: (child: number) => void) => void
  readonly outside: (node: number) => GraphCount
  readonly isTarget: (node: number) => boolean
}

/**
 * Tarjan's walk from `roots` over the nodes `inside` admits, counting each
 * component once it closes: its targets, which end a path, and the counts
 * of the components and outside nodes its edges leave for.
 */
function countRegion(
  roots: ArrayLike<number>,
  region: Region,
  counts: Counts,
  { index, low, tag, onStack }: TarjanMarks,
  epoch: number,
  work: GraphQueryWork,
): void {
  let next = 1
  const stack: number[] = []
  const frames: { node: number; children: number[]; at: number }[] = []
  const childrenOf = (node: number) => {
    const found: number[] = []
    if (!region.isTarget(node)) {
      region.children(node, child => found.push(child))
    }
    work.step(found.length + 1)
    return found
  }
  const open = (node: number) => {
    tag[node] = epoch
    index[node] = next
    low[node] = next
    next++
    stack.push(node)
    onStack[node] = epoch
    frames.push({ node, children: childrenOf(node), at: 0 })
  }
  for (let at = 0; at < roots.length; at++) {
    const root = roots[at] ?? 0
    if (!region.inside(root) || tag[root] === epoch) {
      continue
    }
    open(root)
    while (frames.length) {
      const frame = frames[frames.length - 1]
      if (!frame) {
        break
      }
      if (frame.at < frame.children.length) {
        const child = frame.children[frame.at++] ?? 0
        if (!region.inside(child)) {
          continue
        }
        if (tag[child] !== epoch) {
          open(child)
        } else if (onStack[child] === epoch) {
          low[frame.node] = Math.min(low[frame.node] ?? 0, index[child] ?? 0)
        }
        continue
      }
      frames.pop()
      const { node } = frame
      const parent = frames[frames.length - 1]
      if (parent) {
        low[parent.node] = Math.min(low[parent.node] ?? 0, low[node] ?? 0)
      }
      if (low[node] !== index[node]) {
        continue
      }
      const members: number[] = []
      let member: number | undefined
      do {
        member = stack.pop()
        if (member !== undefined) {
          onStack[member] = 0
          members.push(member)
        }
      } while (member !== undefined && member !== node)
      const component = index[node] ?? 0
      let count: GraphCount = 0
      for (const at of members) {
        index[at] = component
      }
      for (const at of members) {
        if (region.isTarget(at)) {
          count = addCounts(count, 1)
          continue
        }
        region.children(at, child => {
          if (!region.inside(child)) {
            count = addCounts(count, region.outside(child))
          } else if (index[child] !== component || tag[child] !== epoch) {
            count = addCounts(count, counts.get(child))
          }
        })
      }
      for (const at of members) {
        counts.set(at, count)
        index[at] = 0xffffffff
      }
    }
  }
}

/**
 * Path counts per walk identity, by shadow delta: one count over the
 * unrewritten walk, then per context only over its shadow, where a rewrite
 * can change what a node reaches. Outside the shadow, a node's paths are
 * those of the unrewritten walk.
 */
export async function identityCounts(
  model: GraphQueryModel,
  targets: ArrayLike<number>,
  work: GraphQueryWork,
  restrictor: GraphPathRestrictor = 'sccOnce',
): Promise<GraphIdentityCounts> {
  if (restrictor !== 'sccOnce') {
    throw new Error(`No restrictor ${String(restrictor)}`)
  }
  const { size, step } = model
  const pooled = [0, 1, 2, 3, 4, 5].map(() => model.scratch.take())
  const [target, cone, tag, inShadow, rooted, onStack] = pooled
  try {
    if (!target || !cone || !tag || !inShadow || !rooted || !onStack) {
      throw new Error('No scratch')
    }
    const targetTag = nextTag(target)
    for (let at = 0; at < targets.length; at++) {
      target.marks[targets[at] ?? 0] = targetTag
    }
    const isTarget = (node: number) => target.marks[node] === targetTag
    const coneTag = nextTag(cone)
    const coneNodes: number[] = []
    for (let at = 0; at < targets.length; at++) {
      const node = targets[at] ?? 0
      if (cone.marks[node] !== coneTag) {
        cone.marks[node] = coneTag
        coneNodes.push(node)
      }
    }
    for (let at = 0; at < coneNodes.length; at++) {
      const parents = listOf(model.reverseStep, coneNodes[at] ?? 0)
      work.step(parents.length + 1)
      for (const parent of parents) {
        if (cone.marks[parent] !== coneTag) {
          cone.marks[parent] = coneTag
          coneNodes.push(parent)
        }
      }
    }
    const inCone = (node: number) => cone.marks[node] === coneTag
    const marks: TarjanMarks = {
      index: new Uint32Array(size),
      low: new Uint32Array(size),
      tag: tag.marks,
      onStack: onStack.marks,
    }
    const nextEpoch = () => {
      const epoch = nextTag(tag)
      onStack.tag = epoch
      return epoch
    }
    const base = new Counts(size)
    const baseOf = (node: number) => (inCone(node) ? base.get(node) : 0)
    const { full } = model
    const components = coneNodes.map(node => full.of[node] ?? 0).sort((a, b) => a - b)
    work.step(components.length)
    for (const [at, component] of components.entries()) {
      if (at > 0 && components[at - 1] === component) {
        continue
      }
      const members = listOf(full.members, component)
      const [first = 0] = members
      if (members.some(isTarget)) {
        if (members.length === 1) {
          base.set(first, 1)
          continue
        }
        countRegion(
          members,
          {
            inside: node => full.of[node] === component,
            children: (node, emit) => listOf(step, node).forEach(emit),
            outside: baseOf,
            isTarget,
          },
          base,
          marks,
          nextEpoch(),
          work,
        )
        continue
      }
      let count: GraphCount = 0
      for (const member of members) {
        const children = listOf(step, member)
        work.step(children.length)
        for (const child of children) {
          if (full.of[child] !== component) {
            count = addCounts(count, baseOf(child))
          }
        }
      }
      for (const member of members) {
        base.set(member, count)
      }
    }
    const byContext = new Map<number, number[]>()
    for (const [identity, { context }] of model.identities.entries()) {
      const list = byContext.get(context)
      if (list) {
        list.push(identity)
      } else {
        byContext.set(context, [identity])
      }
    }
    const found: number[] = []
    const counts: GraphCount[] = []
    const shadowed = new Counts(size)
    for (const [context, identities] of [...byContext].sort(
      ([a], [b]) => a - b,
    )) {
      let value = baseOf
      if (context !== 0) {
        const shadowTag = nextTag(inShadow)
        for (const node of model.shadow(context, work)) {
          inShadow.marks[node] = shadowTag
        }
        const to = model.contexts[context]?.to ?? new Map<number, number>()
        const inside = (node: number) => inShadow.marks[node] === shadowTag
        const roots: number[] = []
        const rootTag = nextTag(rooted)
        for (const identity of identities) {
          for (const root of model.identities[identity]?.roots ?? []) {
            if (inside(root) && rooted.marks[root] !== rootTag) {
              rooted.marks[root] = rootTag
              roots.push(root)
            }
          }
        }
        const epoch = nextEpoch()
        countRegion(
          roots,
          {
            inside,
            children: (node, emit) => {
              for (const child of listOf(step, node)) {
                emit(model.isFrom[child] ? (to.get(child) ?? child) : child)
              }
            },
            outside: baseOf,
            isTarget,
          },
          shadowed,
          marks,
          epoch,
          work,
        )
        value = node =>
          inside(node)
            ? tag.marks[node] === epoch
              ? shadowed.get(node)
              : 0
            : baseOf(node)
      }
      for (const identity of identities) {
        let count: GraphCount = 0
        for (const root of model.identities[identity]?.roots ?? []) {
          count = addCounts(count, value(root))
        }
        if (!isZero(count)) {
          found.push(identity)
          counts[identity] = count
        }
      }
    }
    const identities = Int32Array.from(found).sort()
    return {
      identities,
      count: identity => counts[identity] ?? 0,
    }
  } finally {
    pooled.forEach(each => model.scratch.give(each))
  }
}
