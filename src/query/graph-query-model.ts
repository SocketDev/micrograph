import { graphRecordOf } from '../graph/graph-validate.js'
import { forEachStronglyConnected } from '../util/sharing.js'
import { shouldYieldEventLoop, yieldEventLoop } from '../util/yield.js'

import type { GraphRecord } from '../graph/graph-records.js'
import type { GraphSpec, GraphWalk } from '../graph/graph-spec.js'
import type { Adjacency } from '../util/sharing.js'
import type {
  GraphQueryNative,
  GraphQueryNativeArrays,
  GraphQueryNativeModel,
} from './graph-query-native.js'

export type GraphQueryBudget = 'steps' | 'time' | 'memory'

const OVER: Record<GraphQueryBudget, (limit: number) => string> = {
  steps: limit => `needs more than ${limit} steps`,
  time: limit => `takes more than ${limit} ms`,
  memory: limit => `keeps more than ${limit} values`,
}

export class GraphQueryBudgetError extends Error {
  constructor(
    readonly operator: string,
    readonly limit: number,
    readonly budget: GraphQueryBudget = 'steps',
  ) {
    super(`${operator} ${OVER[budget](limit)}`)
  }
}

const STEPS_PER_CLOCK = 4096

export class GraphQueryWork {
  spent = 0
  held = 0
  private readonly started = performance.now()
  private clockAt: number

  constructor(
    readonly operator: string,
    readonly limit: number,
    readonly timeLimitMs = Infinity,
    readonly memoryLimit = Infinity,
  ) {
    this.clockAt = timeLimitMs === Infinity ? Infinity : STEPS_PER_CLOCK
  }

  hold(values: number): void {
    this.held += values
    if (this.held > this.memoryLimit) {
      throw new GraphQueryBudgetError(this.operator, this.memoryLimit, 'memory')
    }
  }

  step(count = 1): void {
    this.spent += count
    if (this.spent > this.limit) {
      throw new GraphQueryBudgetError(this.operator, this.limit)
    }
    if (this.spent >= this.clockAt) {
      this.clockAt = this.spent + STEPS_PER_CLOCK
      if (this.ms > this.timeLimitMs) {
        throw new GraphQueryBudgetError(this.operator, this.timeLimitMs, 'time')
      }
    }
  }

  get ms(): number {
    return performance.now() - this.started
  }

  get stepsToClock(): number {
    return this.clockAt - this.spent
  }

  get left(): number {
    return Math.max(0, this.limit - this.spent)
  }

  affords(steps: bigint): boolean {
    const { left } = this
    return left === Infinity || steps <= BigInt(Math.floor(left))
  }
}

export function listOf(lists: Adjacency, at: number): Int32Array {
  return lists.targets.subarray(lists.start[at] ?? 0, lists.start[at + 1] ?? 0)
}

export const NO_LISTS: Adjacency = {
  start: new Int32Array(1),
  targets: new Int32Array(0),
}

function lists(
  size: number,
  of: (at: number) => ArrayLike<number> | undefined,
): Adjacency {
  const start = new Int32Array(size + 1)
  for (let at = 0; at < size; at++) {
    start[at + 1] = (start[at] ?? 0) + (of(at)?.length ?? 0)
  }
  const targets = new Int32Array(start[size] ?? 0)
  for (let at = 0; at < size; at++) {
    const list = of(at)
    if (list) {
      targets.set(list, start[at] ?? 0)
    }
  }
  return { start, targets }
}

export function reverseOf(size: number, forward: Adjacency): Adjacency {
  const start = new Int32Array(size + 1)
  const { targets } = forward
  for (const target of targets) {
    start[target + 1] = (start[target + 1] ?? 0) + 1
  }
  for (let at = 0; at < size; at++) {
    start[at + 1] = (start[at + 1] ?? 0) + (start[at] ?? 0)
  }
  const fill = start.slice(0, size)
  const sources = new Int32Array(targets.length)
  for (let from = 0; from < size; from++) {
    const end = forward.start[from + 1] ?? 0
    for (let edge = forward.start[from] ?? 0; edge < end; edge++) {
      const target = targets[edge] ?? 0
      sources[fill[target] ?? 0] = from
      fill[target] = (fill[target] ?? 0) + 1
    }
  }
  return { start, targets: sources }
}

function keyed(size: number, keys: Int32Array): Adjacency {
  const start = new Int32Array(size + 1)
  for (const key of keys) {
    if (key >= 0) {
      start[key + 1] = (start[key + 1] ?? 0) + 1
    }
  }
  for (let at = 0; at < size; at++) {
    start[at + 1] = (start[at + 1] ?? 0) + (start[at] ?? 0)
  }
  const fill = start.slice(0, size)
  const values = new Int32Array(start[size] ?? 0)
  for (const [at, key] of keys.entries()) {
    if (key >= 0) {
      values[fill[key] ?? 0] = at
      fill[key] = (fill[key] ?? 0) + 1
    }
  }
  return { start, targets: values }
}

/** Strongly connected components, numbered so each comes after those it reaches. */
export type GraphComponents = {
  readonly of: Int32Array
  readonly members: Adjacency
}

async function componentsOf(
  size: number,
  edges: Adjacency,
): Promise<GraphComponents> {
  const of = new Int32Array(size).fill(-1)
  const order: number[] = []
  const start: number[] = [0]
  await forEachStronglyConnected(edges, component => {
    for (const member of component) {
      of[member] = start.length - 1
      order.push(member)
    }
    start.push(order.length)
  })
  return {
    of,
    members: { start: Int32Array.from(start), targets: Int32Array.from(order) },
  }
}

/** The rewrite of a walk source: each `from` read as its `to`. */
export type GraphContext = {
  readonly pairs: Int32Array
  readonly to: ReadonlyMap<number, number>
  readonly from: ReadonlyMap<number, number>
}

/** A walk's roots read under one context; walk sources that share both share it. */
export type GraphWalkIdentity = {
  readonly roots: Int32Array
  readonly context: number
  readonly sources: number[]
}

type Pooled = { readonly marks: Uint32Array; tag: number }

/**
 * Typed marks with an epoch tag, pooled per model: a query takes one, tags
 * what it marks with a fresh epoch, and gives it back.
 */
export class GraphScratch {
  private readonly pool: Pooled[] = []

  constructor(private readonly size: number) {}

  take(): Pooled {
    return this.pool.pop() ?? { marks: new Uint32Array(this.size), tag: 0 }
  }

  give(pooled: Pooled): void {
    this.pool.push(pooled)
  }
}

export function nextTag(pooled: Pooled): number {
  if (pooled.tag === 0xffffffff) {
    pooled.marks.fill(0)
    pooled.tag = 0
  }
  return ++pooled.tag
}

/** Reads the records of a document the spec names, positions kept. */
export function graphQueryRecords(
  spec: GraphSpec,
  doc: readonly unknown[],
): (GraphRecord | undefined)[] {
  return doc.map((record, at) =>
    at === 0 ? undefined : graphRecordOf(spec, record, at),
  )
}

/**
 * One declared walk of a document, laid out for queries: lists per slot the
 * walk reads, both ways, the walk identities its sources read, and the
 * unrewritten condensation of its steps.
 */
export class GraphQueryModel {
  readonly size: number
  readonly kinds: Int32Array
  readonly step: Adjacency
  readonly reverseStep: Adjacency
  readonly roots: Adjacency
  readonly rootListers: Adjacency
  readonly rewrites: Adjacency
  readonly pairFrom: Int32Array
  readonly pairTo: Int32Array
  readonly subjectOf: Int32Array
  readonly crossing: Uint8Array
  readonly unresolved: Uint8Array
  readonly enter: Adjacency
  readonly owners: Adjacency
  readonly names: (string | undefined)[]
  readonly bySubject: Adjacency
  readonly byInto: Adjacency
  readonly contexts: GraphContext[] = []
  readonly identities: GraphWalkIdentity[] = []
  readonly identityOf: Int32Array
  readonly isFrom: Uint8Array
  readonly identitiesReplacingTo = new Map<number, number[]>()
  readonly scratch: GraphScratch
  full: GraphComponents = { of: new Int32Array(0), members: NO_LISTS }
  cut: GraphComponents = { of: new Int32Array(0), members: NO_LISTS }
  frontiers: (readonly number[])[] = []
  private readonly shadows: (Int32Array | undefined)[] = []
  private native: { readonly model: GraphQueryNativeModel; readonly held: number } | undefined

  /** The values its load built, each shared array once; shadows count as each is built. */
  get held(): number {
    const arrays = new Set<HeldValues>([
      ...[this.step, this.reverseStep, this.roots, this.rootListers, this.rewrites, this.enter],
      ...[this.owners, this.bySubject, this.byInto, this.full.members, this.cut.members],
      ...[this.kinds, this.pairFrom, this.pairTo, this.subjectOf, this.crossing, this.unresolved],
      ...[this.identityOf, this.isFrom, this.full.of, this.cut.of, this.names],
    ])
    arrays.delete(NO_LISTS)
    let held = valuesIn(arrays)
    for (const { pairs, to, from } of this.contexts) {
      held += pairs.length + 2 * (to.size + from.size)
    }
    for (const { roots, sources } of this.identities) {
      held += roots.length + sources.length + 1
    }
    for (const replacing of this.identitiesReplacingTo.values()) {
      held += replacing.length + 1
    }
    for (const frontier of new Set(this.frontiers)) {
      held += frontier.length
    }
    return held + this.frontiers.length + (this.native?.held ?? 0)
  }

  private constructor(
    readonly spec: GraphSpec,
    readonly walk: GraphWalk,
    records: readonly (GraphRecord | undefined)[],
  ) {
    const size = records.length
    this.size = size
    const { cross, rewrite } = walk
    this.kinds = Int32Array.from(records, record => record?.kind.index ?? -1)
    const slot = (kind: number, at: number, of: number | undefined) => {
      const record = records[at]
      return of !== undefined && record?.kind.index === kind
        ? record.lists[of]
        : undefined
    }
    this.step = lists(size, at => slot(walk.node, at, walk.step))
    this.reverseStep = reverseOf(size, this.step)
    this.roots = lists(size, at => slot(walk.from, at, walk.roots))
    this.rootListers = reverseOf(size, this.roots)
    this.rewrites = lists(size, at => slot(walk.from, at, rewrite?.slot))
    const pairKind =
      rewrite === undefined
        ? -1
        : (spec.kinds[walk.from]?.defaultForm.slots[rewrite.slot]?.targetKind ??
          -1)
    this.pairFrom = Int32Array.from(
      records,
      (_, at) => slot(pairKind, at, rewrite?.from)?.[0] ?? -1,
    )
    this.pairTo = Int32Array.from(
      records,
      (_, at) => slot(pairKind, at, rewrite?.to)?.[0] ?? -1,
    )
    this.subjectOf = new Int32Array(size).fill(-1)
    this.crossing = new Uint8Array(size)
    this.unresolved = new Uint8Array(size)
    const subjectKeys = new Int32Array(size).fill(-1)
    const intoKeys = new Int32Array(size).fill(-1)
    for (const [at, record] of records.entries()) {
      if (record?.kind.index !== walk.node) {
        continue
      }
      if (walk.unresolved !== undefined && record.form.flags[walk.unresolved]) {
        this.unresolved[at] = 1
      }
      if (cross) {
        const [subject] = record.lists[cross.via] ?? []
        if (subject !== undefined) {
          this.subjectOf[at] = subject
          if (records[subject]?.kind.index === cross.into) {
            this.crossing[at] = 1
            intoKeys[at] = subject
          } else {
            subjectKeys[at] = subject
          }
        }
      }
    }
    this.bySubject = keyed(size, subjectKeys)
    this.byInto = keyed(size, intoKeys)
    this.enter = cross
      ? lists(size, at => slot(cross.into, at, cross.enter))
      : NO_LISTS
    this.owners = cross ? reverseOf(size, this.enter) : NO_LISTS
    this.names = records.map(record =>
      cross && record?.kind.index === walk.from
        ? record.strings[cross.match]
        : undefined,
    )
    this.identityOf = new Int32Array(size).fill(-1)
    this.isFrom = new Uint8Array(size)
    this.scratch = new GraphScratch(size)
  }

  // Each phase is charged as it ends, so a run's limits stop a load midway.
  static async load(
    spec: GraphSpec,
    walkName: string,
    records: readonly (GraphRecord | undefined)[],
    work: GraphQueryWork,
    native?: GraphQueryNative,
  ): Promise<GraphQueryModel> {
    const walk = spec.walks.get(walkName)
    if (!walk) {
      throw new Error(`The spec has no walk ${walkName}`)
    }
    const model = new GraphQueryModel(spec, walk, records)
    let charged = 0
    const phase = (steps: number) => {
      work.step(steps)
      const { held } = model
      work.hold(held - charged)
      charged = held
    }
    const linear = model.size + model.step.targets.length
    phase(linear + model.roots.targets.length + model.rewrites.targets.length)
    model.indexIdentities()
    phase(model.size)
    model.full = await componentsOf(model.size, model.step)
    phase(linear)
    if (model.contexts.length > 1) {
      model.cut = await componentsOf(model.size, model.cutEdges())
      phase(linear)
      await model.indexFrontiers()
    } else {
      model.cut = model.full
    }
    phase(model.contexts.length > 1 ? linear : 0)
    if (native) {
      // Charged as memory alone, so a run spends the same steps either way.
      const arrays = model.nativeArrays()
      model.native = {
        model: new native.NativeModel(arrays),
        held: valuesIn(Object.values(arrays)),
      }
      phase(0)
    }
    return model
  }

  private nativeArrays(): GraphQueryNativeArrays {
    const { identities, contexts, frontiers } = this
    return {
      step: this.step,
      reverseStep: this.reverseStep,
      rootListers: this.rootListers,
      identityOf: this.identityOf,
      identityRoots: lists(identities.length, at => identities[at]?.roots),
      identityContext: Int32Array.from(identities, ({ context }) => context),
      full: this.full,
      cut: this.hasRewrites ? this.cut : { of: new Int32Array(0), members: NO_LISTS },
      isFrom: this.isFrom,
      frontiers: lists(frontiers.length, at =>
        frontiers[at] === MANY ? undefined : frontiers[at],
      ),
      frontierMany: Uint8Array.from(frontiers, set => (set === MANY ? 1 : 0)),
      contexts: lists(contexts.length, at => contexts[at]?.pairs),
      replacingTo: lists(this.size, at => this.identitiesReplacingTo.get(at)),
    }
  }

  get hasRewrites(): boolean {
    return this.contexts.length > 1
  }

  private indexIdentities(): void {
    const contextOf = new Map<string, number>([['', 0]])
    const identityOfKey = new Map<string, number>()
    this.contexts.push({
      pairs: new Int32Array(0),
      to: new Map(),
      from: new Map(),
    })
    for (let source = 0; source < this.size; source++) {
      if (this.kinds[source] !== this.walk.from) {
        continue
      }
      const rewrites = listOf(this.rewrites, source)
      const pairs = new Int32Array(rewrites.length * 2)
      for (const [at, rewrite] of rewrites.entries()) {
        pairs[2 * at] = this.pairFrom[rewrite] ?? -1
        pairs[2 * at + 1] = this.pairTo[rewrite] ?? -1
      }
      const key = pairs.join()
      let context = contextOf.get(key)
      if (context === undefined) {
        context = this.contexts.length
        const to = new Map<number, number>()
        const from = new Map<number, number>()
        for (let at = 0; at < pairs.length; at += 2) {
          const source = pairs[at] ?? -1
          const target = pairs[at + 1] ?? -1
          to.set(source, target)
          from.set(target, source)
          this.isFrom[source] = 1
        }
        this.contexts.push({ pairs, to, from })
        contextOf.set(key, context)
      }
      const roots = listOf(this.roots, source)
      const identityKey = `${context}|${roots.join()}`
      let identity = identityOfKey.get(identityKey)
      if (identity === undefined) {
        identity = this.identities.length
        this.identities.push({ roots: roots.slice(), context, sources: [] })
        identityOfKey.set(identityKey, identity)
      }
      this.identities[identity]?.sources.push(source)
      this.identityOf[source] = identity
    }
    for (const [identity, { context }] of this.identities.entries()) {
      for (const to of this.contexts[context]?.from.keys() ?? []) {
        const found = this.identitiesReplacingTo.get(to)
        if (found) {
          found.push(identity)
        } else {
          this.identitiesReplacingTo.set(to, [identity])
        }
      }
    }
  }

  private cutEdges(): Adjacency {
    return lists(this.size, at =>
      Array.from(listOf(this.step, at)).filter(target => !this.isFrom[target]),
    )
  }

  // Per component of the graph without edges into rewritten nodes: the
  // rewritten nodes first met below it. Sets are shared where one stands for
  // another; past a budget linear in the graph a set is left to the walk.
  private async indexFrontiers(): Promise<void> {
    const { of, members } = this.cut
    const count = members.start.length - 1
    const frontiers = new Array<readonly number[]>(count)
    let budget = 8 * (this.size + this.step.targets.length)
    for (let component = 0; component < count; component++) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const own: number[] = []
      const sets = new Set<readonly number[]>()
      for (const at of listOf(members, component)) {
        for (const target of listOf(this.step, at)) {
          if (this.isFrom[target]) {
            own.push(target)
            continue
          }
          const below = of[target] ?? -1
          if (below !== component) {
            const known = frontiers[below] ?? NONE
            if (known.length || known === MANY) {
              sets.add(known)
            }
          }
        }
      }
      const [only] = sets
      if (sets.has(MANY)) {
        frontiers[component] = MANY
      } else if (
        only &&
        sets.size === 1 &&
        own.every(node => includes(only, node))
      ) {
        frontiers[component] = only
      } else if (!own.length && !sets.size) {
        frontiers[component] = NONE
      } else {
        const cost =
          own.length + [...sets].reduce((sum, set) => sum + set.length, 0)
        if (cost > budget) {
          frontiers[component] = MANY
        } else {
          budget -= cost
          frontiers[component] = sortedUnion([own, ...sets])
        }
      }
    }
    this.frontiers = frontiers
  }

  /**
   * The nodes that reach, unrewritten, a node with a step into one the
   * context rewrites. Outside it a walk under the context reads as the
   * unrewritten walk does. Built on first use.
   */
  shadow(context: number, work: GraphQueryWork): Int32Array {
    const known = this.shadows[context]
    if (known) {
      return known
    }
    const pooled = this.scratch.take()
    try {
      const tag = nextTag(pooled)
      const { marks } = pooled
      const found: number[] = []
      const add = (node: number) => {
        if (marks[node] !== tag) {
          marks[node] = tag
          found.push(node)
        }
      }
      const { start, targets } = this.reverseStep
      const addParents = (node: number) => {
        const end = start[node + 1] ?? 0
        for (let edge = start[node] ?? 0; edge < end; edge++) {
          add(targets[edge] ?? 0)
        }
        return end - (start[node] ?? 0)
      }
      for (const from of this.contexts[context]?.to.keys() ?? []) {
        work.step(addParents(from))
      }
      for (let at = 0; at < found.length; at++) {
        work.step(addParents(found[at] ?? 0) + 1)
      }
      const shadow = Int32Array.from(found).sort()
      work.hold(shadow.length)
      this.shadows[context] = shadow
      return shadow
    } finally {
      this.scratch.give(pooled)
    }
  }

  positionsOf(kind: number): number[] {
    const found: number[] = []
    for (let at = 0; at < this.size; at++) {
      if (this.kinds[at] === kind) {
        found.push(at)
      }
    }
    return found
  }

  /** The walk nodes whose subject is one of `subjects`, crossings left out. */
  naming(subjects: ArrayLike<number>): number[] {
    const found: number[] = []
    for (let at = 0; at < subjects.length; at++) {
      for (const node of listOf(this.bySubject, subjects[at] ?? 0)) {
        found.push(node)
      }
    }
    return found.sort((a, b) => a - b)
  }

  /** The subject of a walk node that crosses into nothing. */
  plainSubjectOf(node: number): number {
    return this.crossing[node] ? -1 : (this.subjectOf[node] ?? -1)
  }

  sourcesOf(identity: number): readonly number[] {
    return this.identities[identity]?.sources ?? []
  }

  contextOf(source: number): GraphContext | undefined {
    return this.contexts[
      this.identities[this.identityOf[source] ?? -1]?.context ?? -1
    ]
  }

  /**
   * For each walk identity that reaches a node of `targets`, the ones it
   * reaches. Only identities whose roots, or whose context's rewritten
   * nodes, reach a target unrewritten can reach one under a rewrite.
   */
  async identityHits(
    targets: ArrayLike<number>,
    work: GraphQueryWork,
  ): Promise<Map<number, number[]>> {
    const hits = new Map<number, number[]>()
    if (!targets.length) {
      return hits
    }
    if (this.native) {
      return this.nativeHits(this.native.model, targets, work)
    }
    const pooled = [0, 1, 2, 3].map(() => this.scratch.take())
    const visited = new Uint32Array(this.cut.members.start.length)
    try {
      await this.hitsWith(pooled, visited, targets, work, hits)
    } finally {
      pooled.forEach(each => this.scratch.give(each))
    }
    return hits
  }

  private async nativeHits(
    native: GraphQueryNativeModel,
    targets: ArrayLike<number>,
    work: GraphQueryWork,
  ): Promise<Map<number, number[]>> {
    const answer = await native.hits(
      targets instanceof Int32Array ? targets : Int32Array.from(targets),
      work.left,
      work.timeLimitMs - work.ms,
      work.stepsToClock,
    )
    work.step(answer.steps)
    if (answer.over === 'steps') {
      throw new GraphQueryBudgetError(work.operator, work.limit)
    }
    if (answer.over === 'time') {
      throw new GraphQueryBudgetError(work.operator, work.timeLimitMs, 'time')
    }
    const hits = new Map<number, number[]>()
    for (const [at, identity] of answer.identities.entries()) {
      hits.set(
        identity,
        Array.from(listOf(answer, at)),
      )
    }
    return hits
  }

  private async hitsWith(
    [target, fullCone, cutCone, seen]: Pooled[],
    visited: Uint32Array,
    targets: ArrayLike<number>,
    work: GraphQueryWork,
    hits: Map<number, number[]>,
  ): Promise<void> {
    if (!target || !fullCone || !cutCone || !seen) {
      return
    }
    const isTarget: Marks = { marks: target.marks, tag: nextTag(target) }
    for (let at = 0; at < targets.length; at++) {
      isTarget.marks[targets[at] ?? 0] = isTarget.tag
    }
    const full = this.cone(targets, undefined, fullCone, work)
    const fullBelow = this.belowSets(this.full, full, isTarget, undefined, work)
    const plain = new Set<number>()
    const rewritten = new Set<number>()
    for (const at of full.nodes) {
      for (const source of listOf(this.rootListers, at)) {
        const identity = this.identityOf[source] ?? -1
        if (this.identities[identity]?.context === 0) {
          plain.add(identity)
        } else {
          rewritten.add(identity)
        }
      }
      for (const identity of this.identitiesReplacingTo.get(at) ?? []) {
        rewritten.add(identity)
      }
    }
    work.step(plain.size + rewritten.size)
    for (const identity of [...plain].sort((a, b) => a - b)) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const found = new Set<number>()
      const mark: Marks = { marks: seen.marks, tag: nextTag(seen) }
      for (const root of this.identities[identity]?.roots ?? []) {
        if (full.marks[root] === full.tag) {
          this.collect(
            root,
            this.full,
            fullBelow,
            full,
            isTarget,
            undefined,
            mark,
            work,
            found,
          )
        }
      }
      if (found.size) {
        hits.set(
          identity,
          [...found].sort((a, b) => a - b),
        )
      }
    }
    if (!rewritten.size) {
      return
    }
    const cut = this.cone(targets, this.isFrom, cutCone, work)
    const cutBelow = this.belowSets(this.cut, cut, isTarget, this.isFrom, work)
    for (const identity of [...rewritten].sort((a, b) => a - b)) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const { context, roots } = this.identities[identity] ?? {
        context: 0,
        roots: new Int32Array(0),
      }
      const replaced = this.contexts[context]?.to ?? new Map<number, number>()
      const found = new Set<number>()
      const mark: Marks = { marks: seen.marks, tag: nextTag(seen) }
      const tag = mark.tag
      const pending: number[] = []
      const enter = (node: number) => {
        const component = this.cut.of[node] ?? 0
        if (visited[component] !== tag) {
          visited[component] = tag
          work.step()
          pending.push(node)
        }
      }
      for (const root of roots) {
        enter(root)
      }
      for (let node = pending.pop(); node !== undefined; node = pending.pop()) {
        if (cut.marks[node] === cut.tag) {
          this.collect(
            node,
            this.cut,
            cutBelow,
            cut,
            isTarget,
            this.isFrom,
            mark,
            work,
            found,
          )
        }
        const component = this.cut.of[node] ?? 0
        const frontier = this.frontiers[component] ?? NONE
        if (frontier !== MANY) {
          work.step(frontier.length)
          for (const source of frontier) {
            enter(replaced.get(source) ?? source)
          }
          continue
        }
        for (const at of listOf(this.cut.members, component)) {
          for (const child of listOf(this.step, at)) {
            work.step()
            enter(this.isFrom[child] ? (replaced.get(child) ?? child) : child)
          }
        }
      }
      if (found.size) {
        hits.set(
          identity,
          [...found].sort((a, b) => a - b),
        )
      }
    }
  }

  // Nodes that reach a target; with `cut`, without passing through a
  // rewritten node on the way.
  private cone(
    targets: ArrayLike<number>,
    cut: Uint8Array | undefined,
    pooled: Pooled,
    work: GraphQueryWork,
  ): Cone {
    const tag = nextTag(pooled)
    const { marks } = pooled
    const nodes: number[] = []
    for (let at = 0; at < targets.length; at++) {
      const target = targets[at] ?? 0
      if (marks[target] !== tag) {
        marks[target] = tag
        nodes.push(target)
      }
    }
    for (let next = 0; next < nodes.length; next++) {
      const node = nodes[next] ?? 0
      if (cut?.[node]) {
        continue
      }
      const sources = listOf(this.reverseStep, node)
      work.step(sources.length + 1)
      for (const source of sources) {
        if (marks[source] !== tag) {
          marks[source] = tag
          nodes.push(source)
        }
      }
    }
    return { marks, tag, nodes }
  }

  private belowSets(
    components: GraphComponents,
    cone: Cone,
    isTarget: Marks,
    cut: Uint8Array | undefined,
    work: GraphQueryWork,
  ): Map<number, readonly number[]> {
    const order = [
      ...new Set(cone.nodes.map(at => components.of[at] ?? 0)),
    ].sort((a, b) => a - b)
    work.step(order.length)
    let budget = 8 * (cone.nodes.length + 1) + 64
    const below = new Map<number, readonly number[]>()
    for (const component of order) {
      const own: number[] = []
      const sets = new Set<readonly number[]>()
      for (const at of listOf(components.members, component)) {
        if (isTarget.marks[at] === isTarget.tag) {
          own.push(at)
        }
        for (const target of listOf(this.step, at)) {
          if (cut?.[target] || cone.marks[target] !== cone.tag) {
            continue
          }
          const child = components.of[target] ?? 0
          if (child !== component) {
            const known = below.get(child)
            if (known) {
              sets.add(known)
            }
          }
        }
      }
      own.sort((a, b) => a - b)
      const [only] = sets
      if (sets.has(MANY)) {
        below.set(component, MANY)
      } else if (
        only &&
        sets.size === 1 &&
        own.every(target => includes(only, target))
      ) {
        below.set(component, only)
      } else if (own.length || sets.size) {
        const cost =
          own.length + [...sets].reduce((sum, set) => sum + set.length, 0)
        work.step(cost)
        if (cost > budget) {
          below.set(component, MANY)
        } else {
          budget -= cost
          below.set(component, sortedUnion([own, ...sets]))
        }
      }
    }
    return below
  }

  private collect(
    root: number,
    components: GraphComponents,
    below: Map<number, readonly number[]>,
    cone: Cone,
    isTarget: Marks,
    cut: Uint8Array | undefined,
    seen: Marks,
    work: GraphQueryWork,
    found: Set<number>,
  ): void {
    const known = below.get(components.of[root] ?? 0)
    if (known !== MANY) {
      known?.forEach(target => found.add(target))
      return
    }
    const pending = [root]
    for (let node = pending.pop(); node !== undefined; node = pending.pop()) {
      if (seen.marks[node] === seen.tag) {
        continue
      }
      seen.marks[node] = seen.tag
      work.step()
      if (isTarget.marks[node] === isTarget.tag) {
        found.add(node)
      }
      const set = below.get(components.of[node] ?? 0)
      if (set !== MANY && node !== root) {
        set?.forEach(target => found.add(target))
        continue
      }
      for (const child of listOf(this.step, node)) {
        if (
          cone.marks[child] === cone.tag &&
          !cut?.[child] &&
          seen.marks[child] !== seen.tag
        ) {
          pending.push(child)
        }
      }
    }
  }
}

type Marks = { readonly marks: Uint32Array; readonly tag: number }

type Cone = Marks & { readonly nodes: number[] }

export const MANY: readonly number[] = []
const NONE: readonly number[] = []

type HeldValues = Adjacency | GraphComponents | { readonly length: number }

function valuesIn(parts: Iterable<HeldValues>): number {
  let held = 0
  for (const part of parts) {
    if ('length' in part) {
      held += part.length
    } else if ('members' in part) {
      held += valuesIn([part.of, part.members])
    } else {
      held += part.start.length + part.targets.length
    }
  }
  return held
}

function includes(sorted: readonly number[], value: number): boolean {
  let low = 0
  let high = sorted.length
  while (low < high) {
    const middle = (low + high) >>> 1
    if ((sorted[middle] ?? 0) < value) {
      low = middle + 1
    } else {
      high = middle
    }
  }
  return sorted[low] === value
}

function sortedUnion(sets: Iterable<readonly number[]>): number[] {
  const all = new Set<number>()
  for (const set of sets) {
    for (const value of set) {
      all.add(value)
    }
  }
  return [...all].sort((a, b) => a - b)
}
