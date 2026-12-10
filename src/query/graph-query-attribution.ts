import { listOf, nextTag } from './graph-query-model.js'
import { forEachStronglyConnected } from '../util/sharing.js'
import { shouldYieldEventLoop, yieldEventLoop } from '../util/yield.js'

import type { GraphQueryModel, GraphQueryWork } from './graph-query-model.js'
import type { GraphCrossings } from './graph-query-members.js'

/** A walk source whose walk holds a crossing into an `into` that reaches the target. */
export type GraphCrossingReach = {
  readonly source: number
  readonly node: number
}

type Bits = Uint32Array

/**
 * Which walk sources reach each of many subjects, and through which root.
 * Below every node a context rewrites, it reads as the unrewritten walk
 * does, so a context recomputes only above them.
 */
export class GraphAttribution {
  private constructor(
    readonly model: GraphQueryModel,
    readonly subjects: readonly number[],
    private readonly start: Int32Array,
    private readonly sources: Int32Array,
    private readonly roots: Int32Array,
    private readonly indexOf: ReadonlyMap<number, number>,
    readonly reachBytes: number,
  ) {
    this.stamps = new Uint32Array(model.size)
  }

  private readonly stamps: Uint32Array
  private generation = 0

  get answerBytes(): number {
    return (
      this.start.byteLength + this.sources.byteLength + this.roots.byteLength
    )
  }

  get pairs(): number {
    return this.sources.length
  }

  static async build(
    model: GraphQueryModel,
    subjects: readonly number[],
    work: GraphQueryWork,
  ): Promise<GraphAttribution> {
    const sinks = model.naming(subjects)
    const bitOf = new Int32Array(model.size).fill(-1)
    for (const [bit, sink] of sinks.entries()) {
      bitOf[sink] = bit
    }
    const words = Math.ceil(sinks.length / 32)
    const { full } = model
    const plain = await plainReach(model, sinks, bitOf, words, work)
    let reachBytes = plain.bytes
    const plainOf = (dependency: number) =>
      plain.bits[full.of[dependency] ?? -1]
    const rootBits: (ReadonlyMap<number, Bits | undefined> | undefined)[] = []
    const rootsByContext: number[][] = model.contexts.map(() => [])
    for (const { context, roots } of model.identities) {
      rootsByContext[context]?.push(...roots)
    }
    for (const [index, context] of model.contexts.entries()) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      if (index === 0 || !context.to.size) {
        continue
      }
      const found = await classReach(
        model,
        index,
        rootsByContext[index] ?? [],
        plainOf,
        bitOf,
        words,
        work,
      )
      reachBytes += found.bytes
      rootBits[index] = found.roots
    }
    const indexOf = new Map<number, number>()
    for (const [at, subject] of subjects.entries()) {
      indexOf.set(subject, at)
    }
    const targetOf = new Int32Array(sinks.length)
    for (const [bit, sink] of sinks.entries()) {
      targetOf[bit] = indexOf.get(model.plainSubjectOf(sink)) ?? -1
    }
    const counts = new Int32Array(subjects.length + 1)
    const seen = new Int32Array(subjects.length).fill(-1)
    let visit = 0
    const each = (
      emit: (target: number, tree: number, direct: number) => void,
    ) => {
      for (const [tree, { context, roots }] of model.identities.entries()) {
        for (const root of roots) {
          const bits = rootBits[context]?.has(root)
            ? rootBits[context]?.get(root)
            : plainOf(root)
          if (!bits) {
            continue
          }
          visit++
          for (let word = 0; word < bits.length; word++) {
            let value: number = bits[word] ?? 0
            while (value) {
              const low: number = value & -value
              const bit: number = word * 32 + 31 - Math.clz32(low)
              value ^= low
              const target = targetOf[bit] ?? -1
              if (target >= 0 && seen[target] !== visit) {
                seen[target] = visit
                emit(target, tree, root)
              }
            }
          }
        }
      }
    }
    each((target, tree) => {
      counts[target + 1] =
        (counts[target + 1] ?? 0) + model.sourcesOf(tree).length
    })
    for (let at = 0; at < subjects.length; at++) {
      counts[at + 1] = (counts[at + 1] ?? 0) + (counts[at] ?? 0)
    }
    const total = counts[subjects.length] ?? 0
    work.step(total)
    const sources = new Int32Array(total)
    const roots = new Int32Array(total)
    const fill = counts.slice(0, subjects.length)
    seen.fill(-1)
    visit = 0
    each((target, tree, root) => {
      for (const source of model.sourcesOf(tree)) {
        const at = fill[target] ?? 0
        sources[at] = source
        roots[at] = root
        fill[target] = at + 1
      }
    })
    return new GraphAttribution(
      model,
      subjects,
      counts,
      sources,
      roots,
      indexOf,
      reachBytes,
    )
  }

  /** The walk sources whose own walk reaches the subject, each with the root it comes in through. */
  reachersOf(subject: number): {
    readonly sources: Int32Array
    readonly roots: Int32Array
  } {
    const at = this.indexOf.get(subject)
    if (at === undefined) {
      return { sources: new Int32Array(0), roots: new Int32Array(0) }
    }
    const from = this.start[at] ?? 0
    const to = this.start[at + 1] ?? 0
    return {
      sources: this.sources.subarray(from, to),
      roots: this.roots.subarray(from, to),
    }
  }

  /** The `into`s that reach the subject, through their own walk sources or crossings. */
  intosOf(
    subject: number,
    crossings: GraphCrossings,
    work: GraphQueryWork,
  ): Int32Array {
    const { model } = this
    if (this.generation === 0xffffffff) {
      this.stamps.fill(0)
      this.generation = 0
    }
    const tag = ++this.generation
    const { stamps } = this
    const found: number[] = []
    const reach = (source: number) => {
      for (const into of listOf(model.owners, source)) {
        if (stamps[into] !== tag) {
          stamps[into] = tag
          found.push(into)
        }
      }
    }
    const { sources } = this.reachersOf(subject)
    work.step(sources.length)
    sources.forEach(source => reach(source))
    for (let at = 0; at < found.length; at++) {
      for (const { identity: tree } of crossings.byInto.get(found[at] ?? -1) ??
        []) {
        work.step()
        for (const source of model.sourcesOf(tree)) {
          reach(source)
        }
      }
    }
    return Int32Array.from(found).sort()
  }

  /** Where `intos`, as `intosOf` gave them, carry the subject into other walk sources. */
  crossingReach(
    intos: Int32Array,
    crossings: GraphCrossings,
  ): GraphCrossingReach[] {
    const found: GraphCrossingReach[] = []
    for (const into of intos) {
      for (const { identity, node } of crossings.byInto.get(into) ?? []) {
        for (const source of this.model.sourcesOf(identity)) {
          found.push({ source, node })
        }
      }
    }
    return found.sort((x, y) => x.source - y.source || x.node - y.node)
  }
}

function union(
  arrays: readonly Bits[],
  own: readonly number[],
  words: number,
  work: GraphQueryWork,
): Bits | undefined {
  const distinct = [...new Set(arrays)]
  const [only] = distinct
  if (!own.length && distinct.length <= 1) {
    return only
  }
  const bits = new Uint32Array(words)
  work.step(words * distinct.length + own.length)
  for (const array of distinct) {
    for (let word = 0; word < words; word++) {
      bits[word] = (bits[word] ?? 0) | (array[word] ?? 0)
    }
  }
  for (const bit of own) {
    bits[bit >>> 5] = (bits[bit >>> 5] ?? 0) | (1 << (bit & 31))
  }
  return bits
}

// Components come children first, so each one's targets are its own and its children's.
async function plainReach(
  model: GraphQueryModel,
  sinks: readonly number[],
  bitOf: Int32Array,
  words: number,
  work: GraphQueryWork,
): Promise<{ bits: (Bits | undefined)[]; bytes: number }> {
  const { full } = model
  const count = full.members.start.length - 1
  const inCone = new Uint8Array(count)
  const pending = [...sinks]
  const marked = new Uint8Array(model.size)
  for (const sink of sinks) {
    marked[sink] = 1
  }
  const reverse = model.reverseStep
  for (let node = pending.pop(); node !== undefined; node = pending.pop()) {
    inCone[full.of[node] ?? 0] = 1
    const end = reverse.start[node + 1] ?? 0
    const first = reverse.start[node] ?? 0
    work.step(end - first + 1)
    for (let edge = first; edge < end; edge++) {
      const source = reverse.targets[edge] ?? 0
      if (!marked[source]) {
        marked[source] = 1
        pending.push(source)
      }
    }
  }
  const { start, targets } = model.step
  const bits: (Bits | undefined)[] = new Array<Bits | undefined>(count)
  let bytes = 0
  for (let component = 0; component < count; component++) {
    if (!inCone[component]) {
      continue
    }
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    const own: number[] = []
    const arrays: Bits[] = []
    for (const at of listOf(full.members, component)) {
      const bit = bitOf[at] ?? -1
      if (bit >= 0) {
        own.push(bit)
      }
      const end = start[at + 1] ?? 0
      const first = start[at] ?? 0
      work.step(end - first)
      for (let edge = first; edge < end; edge++) {
        const below = full.of[targets[edge] ?? 0] ?? -1
        const known = below === component ? undefined : bits[below]
        if (known) {
          arrays.push(known)
        }
      }
    }
    const made = union(arrays, own, words, work)
    if (made && !arrays.includes(made)) {
      bytes += made.byteLength
    }
    bits[component] = made
  }
  return { bits, bytes }
}

// The nodes above one the context rewrites, as its walks reach them; the
// rest read as in the unrewritten walk.
async function classReach(
  model: GraphQueryModel,
  context: number,
  roots: readonly number[],
  plainOf: (dependency: number) => Bits | undefined,
  bitOf: Int32Array,
  words: number,
  work: GraphQueryWork,
): Promise<{ roots: Map<number, Bits | undefined>; bytes: number }> {
  const from = model.contexts[context]?.to ?? new Map<number, number>()
  const pooled = model.scratch.take()
  try {
    const tag = nextTag(pooled)
    const above = pooled.marks
    for (const node of model.shadow(context, work)) {
      above[node] = tag
    }
    for (const node of from.keys()) {
      above[node] = tag
    }
    const local = new Map<number, number>()
    const nodes: number[] = []
    const lists: number[][] = []
    const outside: Bits[][] = []
    const enter = (node: number) => {
      let at = local.get(node)
      if (at === undefined) {
        at = nodes.length
        local.set(node, at)
        nodes.push(node)
        lists.push([])
        outside.push([])
      }
      return at
    }
    for (const root of roots) {
      if (above[root] === tag) {
        enter(root)
      }
    }
    const { start, targets } = model.step
    for (let next = 0; next < nodes.length; next++) {
      const node = nodes[next] ?? 0
      const end = start[node + 1] ?? 0
      const first = start[node] ?? 0
      work.step(end - first)
      const list = lists[next] ?? []
      const plain = outside[next] ?? []
      for (let edge = first; edge < end; edge++) {
        const child = targets[edge] ?? 0
        const read = from.get(child) ?? child
        if (above[read] === tag) {
          list.push(enter(read))
        } else {
          const bits = plainOf(read)
          if (bits) {
            plain.push(bits)
          }
        }
      }
    }
    const bitsOf: (Bits | undefined)[] = new Array<Bits | undefined>(
      nodes.length,
    )
    const made = new Set<Bits>()
    await forEachStronglyConnected(lists, component => {
      const inside = new Set(component)
      const own: number[] = []
      const arrays: Bits[] = []
      for (const at of component) {
        const bit = bitOf[nodes[at] ?? -1] ?? -1
        if (bit >= 0) {
          own.push(bit)
        }
        arrays.push(...(outside[at] ?? []))
        for (const child of lists[at] ?? []) {
          const known = inside.has(child) ? undefined : bitsOf[child]
          if (known) {
            arrays.push(known)
          }
        }
      }
      const bits = union(arrays, own, words, work)
      if (bits && !arrays.includes(bits)) {
        made.add(bits)
      }
      for (const at of component) {
        bitsOf[at] = bits
      }
    })
    const found = new Map<number, Bits | undefined>()
    const kept = new Set<Bits>()
    for (const root of roots) {
      const at = local.get(root)
      if (at !== undefined) {
        const bits = bitsOf[at]
        found.set(root, bits)
        if (bits && made.has(bits)) {
          kept.add(bits)
        }
      }
    }
    return {
      roots: found,
      bytes: [...kept].reduce((sum, bits) => sum + bits.byteLength, 0),
    }
  } finally {
    model.scratch.give(pooled)
  }
}
