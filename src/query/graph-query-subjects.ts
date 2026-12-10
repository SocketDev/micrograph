import type { GraphQueryWork } from './graph-query-model.js'
import type {
  GraphPathTrie,
  GraphSpec,
  GraphSubject,
  GraphSubjectLevel,
} from '../graph/graph-spec.js'
import type {
  GraphSubjectGraph,
  GraphSubjectIndex,
} from '../overlay/subject-index.js'

// A cell is the nodes a subject path ends in; its subjects are those nodes
// under every prefix in its set, a prefix being the path above the cell's
// anchor. The set is all of them, only some, or all but some.
export const ALL = 0
export const ONLY = 1
export const EXCEPT = 2

export type GraphPrefixMode = typeof ALL | typeof ONLY | typeof EXCEPT

export type GraphCell = {
  readonly a: number
  readonly b: number
  readonly mode: GraphPrefixMode
  readonly list: readonly number[]
}

/** An operation that would list a complemented set's subjects, which are most of the document. */
export class GraphComplementError extends Error {}

export class GraphSubjectsError extends Error {}

type Shape = {
  readonly kind: string
  readonly subject: GraphSubject
  readonly levels: readonly GraphSubjectLevel[]
  readonly paired: boolean
  readonly at: number
  readonly anchor: string
  readonly fixedEnds: boolean
}

type Prefixes = {
  readonly flat: Int32Array
  readonly width: number
  readonly count: number
  byLast?: Map<number, number[]>
}

export type GraphLift =
  | { readonly type: 'end'; readonly from: string; readonly to: string }
  | { readonly type: 'level'; readonly from: string; readonly to: string }
  | {
      readonly type: 'reach'
      readonly from: string
      readonly to: string
      readonly slot: number
      readonly kind: number
    }
  | {
      readonly type: 'name'
      readonly from: string
      readonly to: string
      readonly slot: number
      readonly kind: number
    }

const NO_LIST: readonly number[] = []

function sortedUnique(values: Iterable<number>): number[] {
  const sorted = Array.from(values).sort((a, b) => a - b)
  return sorted.filter((value, at) => at === 0 || value !== sorted[at - 1])
}

function intersect(a: readonly number[], b: readonly number[]): number[] {
  const out: number[] = []
  for (let i = 0, j = 0; i < a.length && j < b.length; ) {
    const x = a[i] ?? 0
    const y = b[j] ?? 0
    if (x === y) {
      out.push(x)
      i++
      j++
    } else if (x < y) {
      i++
    } else {
      j++
    }
  }
  return out
}

function minus(a: readonly number[], b: readonly number[]): number[] {
  const out: number[] = []
  for (let i = 0, j = 0; i < a.length; ) {
    const x = a[i] ?? 0
    const y = b[j]
    if (y === undefined || x < y) {
      out.push(x)
      i++
    } else if (x === y) {
      i++
      j++
    } else {
      j++
    }
  }
  return out
}

function union(a: readonly number[], b: readonly number[]): number[] {
  return sortedUnique([...a, ...b])
}

function levelKey(level: GraphSubjectLevel | undefined): string | undefined {
  switch (level?.type) {
    case 'block':
      return `block:${level.kind}`
    case 'slot':
      return `slot:${level.slot}:${level.kind}`
    case 'walk':
      return `walk:${level.walk.name}`
    default:
      return undefined
  }
}

function sameLevels(
  a: readonly GraphSubjectLevel[],
  b: readonly GraphSubjectLevel[],
): boolean {
  return (
    a.length === b.length &&
    a.every((level, at) => {
      const key = levelKey(level)
      return key !== undefined && key === levelKey(b[at])
    })
  )
}

function hasPath(tries: readonly GraphPathTrie[], path: readonly number[]) {
  let level = tries
  for (const [at, slot] of path.entries()) {
    const found = level.find(trie => trie.slot === slot)
    if (!found) {
      return false
    }
    if (at === path.length - 1) {
      return found.leaf
    }
    level = found.below
  }
  return false
}

/**
 * The subjects a spec declares, held as cells: a subject kind whose last
 * level is reached by a walk, union or reach pairs its anchor with the node
 * reached; every level above the anchor is the first block or a slot.
 */
export class GraphSubjectSpace {
  private readonly shapes = new Map<string, Shape>()
  private readonly prefixes = new Map<string, Map<number, Prefixes>>()
  private readonly listers = new Map<string, Map<number, number[]>>()
  private readonly ranks = new Map<string, Map<number, Map<number, number>>>()
  private readonly below = new Map<string, Map<number, Int32Array>>()
  readonly lifts: readonly GraphLift[]

  constructor(
    readonly spec: GraphSpec,
    readonly graph: GraphSubjectGraph,
    readonly index: GraphSubjectIndex,
  ) {
    for (const [kind, subject] of spec.subjects) {
      this.shapes.set(kind, shapeOf(kind, subject))
    }
    this.lifts = [
      ...liftsOf([...this.shapes.values()]),
      ...namingLifts(spec, [...this.shapes.values()]),
    ]
  }

  get kinds(): readonly string[] {
    return [...this.shapes.keys()]
  }

  shape(kind: string): Shape {
    const shape = this.shapes.get(kind)
    if (!shape) {
      throw new GraphSubjectsError(`The spec has no subject kind ${kind}`)
    }
    return shape
  }

  isPaired(kind: string): boolean {
    return this.shape(kind).paired
  }

  key(kind: string, a: number, b: number): number {
    return this.shape(kind).paired ? a * this.graph.size + b : a
  }

  /** The kind of node a subject kind's cells name as `a`, and as `b`. */
  cellKinds(kind: string): { a: number; b: number } {
    const { levels, at, paired } = this.shape(kind)
    return {
      a: levels[at]?.kind ?? -1,
      b: paired ? (levels[at + 1]?.kind ?? -1) : -1,
    }
  }

  total(kind: string, a: number): number {
    return this.prefixesOf(kind, a).count
  }

  private listersOf(level: GraphSubjectLevel, above: GraphSubjectLevel) {
    if (level.type !== 'slot') {
      throw new GraphSubjectsError('Only slots list a cell anchor')
    }
    const key = `${above.kind}:${level.slot}`
    let found = this.listers.get(key)
    if (!found) {
      found = new Map()
      for (const parent of this.graph.block(above.kind)) {
        const targets = this.graph.targets(parent, level.slot)
        for (let at = 0; at < targets.length; at++) {
          const child = targets[at] ?? -1
          const parents = found.get(child)
          if (!parents) {
            found.set(child, [parent])
          } else if (parents[parents.length - 1] !== parent) {
            parents.push(parent)
          }
        }
      }
      this.listers.set(key, found)
    }
    return found
  }

  /** Where `child` falls in what `parent` lists in the slot. */
  private rankIn(parentKind: number, slot: number, parent: number, child: number) {
    const key = `${parentKind}:${slot}`
    let byParent = this.ranks.get(key)
    if (!byParent) {
      byParent = new Map()
      this.ranks.set(key, byParent)
    }
    let ranks = byParent.get(parent)
    if (!ranks) {
      ranks = new Map()
      const targets = this.graph.targets(parent, slot)
      for (let at = targets.length - 1; at >= 0; at--) {
        ranks.set(targets[at] ?? -1, at)
      }
      byParent.set(parent, ranks)
    }
    return ranks.get(child) ?? -1
  }

  // Subject order: the first block's nodes, then each one's lists in order.
  prefixesOf(kind: string, a: number): Prefixes {
    const shape = this.shape(kind)
    let byAnchor = this.prefixes.get(shape.anchor)
    if (!byAnchor) {
      byAnchor = new Map()
      this.prefixes.set(shape.anchor, byAnchor)
    }
    const known = byAnchor.get(a)
    if (known) {
      return known
    }
    const { levels, at } = shape
    const first = levels[0]
    type Row = { nodes: number[]; ranks: number[] }
    const rowsAbove = (level: number, node: number): Row[] => {
      const here = levels[level]
      const above = levels[level - 1]
      if (level === 0 || !here || !above) {
        return this.graph.kindOf(node) === first?.kind
          ? [{ nodes: [], ranks: [] }]
          : []
      }
      const before = levels[level - 2]
      const rows: Row[] = []
      for (const parent of this.listersOf(here, above).get(node) ?? []) {
        for (const row of rowsAbove(level - 1, parent)) {
          const grand = row.nodes[row.nodes.length - 1] ?? -1
          const rank =
            above.type === 'slot' && before
              ? this.rankIn(before.kind, above.slot, grand, parent)
              : parent
          rows.push({ nodes: [...row.nodes, parent], ranks: [...row.ranks, rank] })
        }
      }
      return rows
    }
    const rows = rowsAbove(at, a)
    rows.sort((x, y) => {
      for (let column = 0; column < x.ranks.length; column++) {
        const order = (x.ranks[column] ?? 0) - (y.ranks[column] ?? 0)
        if (order) {
          return order
        }
      }
      return 0
    })
    const flat = new Int32Array(rows.length * at)
    rows.forEach((row, index) => flat.set(row.nodes, index * at))
    const found = { flat, width: at, count: rows.length }
    byAnchor.set(a, found)
    return found
  }

  prefixAt(kind: string, a: number, index: number): number[] {
    const { flat, width } = this.prefixesOf(kind, a)
    return Array.from(flat.subarray(index * width, (index + 1) * width))
  }

  /** How many subjects of `from` lie under the `index`th path of `to` at `a`. */
  async countBelow(from: string, to: string, a: number, index: number): Promise<number> {
    let byAnchor = this.below.get(`${from} ${to}`)
    if (!byAnchor) {
      byAnchor = new Map()
      this.below.set(`${from} ${to}`, byAnchor)
    }
    let counts = byAnchor.get(a)
    if (!counts) {
      counts = new Int32Array(this.total(to, a)).fill(-1)
      byAnchor.set(a, counts)
    }
    const known = counts[index] ?? -1
    if (known >= 0) {
      return known
    }
    const prefix = this.prefixAt(to, a, index)
    const count = this.shape(from).paired
      ? (await this.ends(from, a, prefix)).length
      : (await this.index.listBelow(from, [...prefix, a])).length
    counts[index] = count
    return count
  }

  /** -1 when `prefix` is no path above `a`. */
  prefixIndex(kind: string, a: number, prefix: readonly number[]): number {
    const prefixes = this.prefixesOf(kind, a)
    const { flat, width, count } = prefixes
    if (width === 0) {
      return count ? 0 : -1
    }
    if (!prefixes.byLast) {
      const byLast = new Map<number, number[]>()
      for (let index = 0; index < count; index++) {
        const last = flat[index * width + width - 1] ?? -1
        const indices = byLast.get(last)
        if (indices) {
          indices.push(index)
        } else {
          byLast.set(last, [index])
        }
      }
      prefixes.byLast = byLast
    }
    for (const index of prefixes.byLast.get(prefix[width - 1] ?? -1) ?? []) {
      let same = true
      for (let column = 0; column < width - 1 && same; column++) {
        same = flat[index * width + column] === prefix[column]
      }
      if (same) {
        return index
      }
    }
    return -1
  }

  /** The nodes a paired kind's cells pair with `a` under `prefix`. */
  async ends(
    kind: string,
    a: number,
    prefix: readonly number[] = [],
  ): Promise<readonly number[]> {
    const { at } = this.shape(kind)
    const path = Array.from({ length: at }, (_, column) => prefix[column] ?? -1)
    path.push(a)
    return this.index.listBelow(kind, path)
  }

  private async fixedEnds(kind: string, a: number) {
    const shape = this.shape(kind)
    if (!shape.fixedEnds) {
      throw new GraphComplementError(
        `What a ${kind} pairs with its anchor depends on the path above it`,
      )
    }
    return this.ends(kind, a, this.prefixAt(kind, a, 0))
  }

  count(kind: string, cell: GraphCell): number {
    switch (cell.mode) {
      case ALL:
        return this.total(kind, cell.a)
      case ONLY:
        return cell.list.length
      case EXCEPT:
        return this.total(kind, cell.a) - cell.list.length
    }
  }

  indices(kind: string, cell: GraphCell): number[] {
    if (cell.mode === ONLY) {
      return [...cell.list]
    }
    const all = Array.from(
      { length: this.total(kind, cell.a) },
      (_, index) => index,
    )
    return cell.mode === ALL ? all : minus(all, cell.list)
  }

  pathOf(kind: string, cell: GraphCell, index: number): number[] {
    const path = [...this.prefixAt(kind, cell.a, index), cell.a]
    return this.shape(kind).paired ? [...path, cell.b] : path
  }

  /** How many subjects of the kind the document has. */
  async universeSize(kind: string, work: GraphQueryWork): Promise<number> {
    const shape = this.shape(kind)
    let total = 0
    for (const a of this.graph.block(this.cellKinds(kind).a)) {
      work.step()
      const prefixes = this.total(kind, a)
      if (prefixes) {
        total +=
          prefixes * (shape.paired ? (await this.fixedEnds(kind, a)).length : 1)
      }
    }
    return total
  }

  /** The cells of every subject of the set's kind but the set's own. */
  async *allBut(set: GraphSubjectSet): AsyncGenerator<GraphCell> {
    const { kind, cells } = set
    const shape = this.shape(kind)
    for (const a of this.graph.block(this.cellKinds(kind).a)) {
      if (!this.total(kind, a)) {
        continue
      }
      for (const b of shape.paired ? await this.fixedEnds(kind, a) : [-1]) {
        const own = cells.get(this.key(kind, a, b))
        const cell = normal(
          this,
          kind,
          own ? complement(own) : { a, b, mode: ALL, list: NO_LIST },
        )
        if (cell) {
          yield cell
        }
      }
    }
  }

  /** The set with its subjects written out. */
  async explicit(
    set: GraphSubjectSet,
    work: GraphQueryWork,
  ): Promise<GraphSubjectSet> {
    if (!set.complemented) {
      return set
    }
    const out = new GraphSubjectSetBuilder(this, set.kind)
    for await (const cell of this.allBut(set)) {
      work.step(1 + cell.list.length)
      out.add(cell.a, cell.b, cell.mode, cell.list)
    }
    return out.done()
  }

  cells(kind: string): GraphCells {
    return new GraphCells(this.isPaired(kind), this.graph.size)
  }

  /** The lifts that take `from` subjects to `to` subjects, shortest first. */
  liftPath(from: string, to: string): GraphLift[] | undefined {
    return (
      this.liftPathOver(from, to, lift => lift.type === 'end') ??
      this.liftPathOver(from, to, () => true)
    )
  }

  private liftPathOver(
    from: string,
    to: string,
    allowed: (lift: GraphLift) => boolean,
  ): GraphLift[] | undefined {
    const pending: { kind: string; path: GraphLift[] }[] = [
      { kind: from, path: [] },
    ]
    const seen = new Set<string>()
    for (let next = pending.shift(); next; next = pending.shift()) {
      if (next.kind === to) {
        return next.path
      }
      if (seen.has(next.kind)) {
        continue
      }
      seen.add(next.kind)
      for (const lift of this.lifts) {
        if (lift.from === next.kind && allowed(lift)) {
          pending.push({ kind: lift.to, path: [...next.path, lift] })
        }
      }
    }
    return undefined
  }

  /** The subject paths one lift makes of a subject path. */
  liftedPaths(lift: GraphLift, path: readonly number[]): number[][] {
    switch (lift.type) {
      case 'end':
        return [path.slice(0, -1)]
      case 'level':
        return [[...path.slice(0, -2), path[path.length - 1] ?? -1]]
      case 'reach': {
        const end = path[path.length - 1] ?? -1
        return Array.from(this.graph.targets(end, lift.slot))
          .filter(node => this.graph.kindOf(node) === lift.kind)
          .map(node => [path[0] ?? -1, node])
      }
      case 'name': {
        const end = path[path.length - 1] ?? -1
        return Array.from(this.graph.targets(end, lift.slot))
          .filter(node => this.graph.kindOf(node) === lift.kind)
          .map(node => [node])
      }
    }
  }
}

function shapeOf(kind: string, subject: GraphSubject): Shape {
  const { levels } = subject
  const last = levels[levels.length - 1]
  const paired =
    last?.type === 'walk' || last?.type === 'union' || last?.type === 'reach'
  const at = paired ? levels.length - 2 : levels.length - 1
  if (at < 0) {
    throw new GraphSubjectsError(`Subject kind ${kind} names no anchor`)
  }
  for (const [depth, level] of levels.slice(0, at + 1).entries()) {
    if (level.type !== (depth === 0 ? 'block' : 'slot')) {
      throw new GraphSubjectsError(
        `Subject kind ${kind} reaches a level above its anchor by no slot`,
      )
    }
  }
  const fixedEnds =
    !paired ||
    last?.type === 'walk' ||
    (last?.type === 'union' && last.parts.every(part => 'each' in part)) ||
    (last?.type === 'reach' && at === 0)
  return {
    kind,
    subject,
    levels,
    paired,
    at,
    anchor: levels
      .slice(0, at + 1)
      .map(levelKey)
      .join('/'),
    fixedEnds,
  }
}

// A subject names a node of a kind that is a subject on its own when its
// end node's kind has one slot that can hold that kind.
function namingLifts(spec: GraphSpec, shapes: readonly Shape[]): GraphLift[] {
  const lifts: GraphLift[] = []
  for (const from of shapes) {
    const end = from.levels[from.levels.length - 1]?.kind ?? -1
    const kind = spec.kinds[end]
    for (const to of shapes) {
      const [only, ...rest] = to.levels
      if (to === from || only?.type !== 'block' || rest.length || !kind) {
        continue
      }
      const roles = new Set(
        kind.forms.flatMap(form =>
          form.slots.flatMap(slot =>
            slot.targetKind === only.kind ? [slot.role] : [],
          ),
        ),
      )
      const [role] = roles
      if (roles.size === 1 && role !== undefined) {
        lifts.push({
          type: 'name',
          from: from.kind,
          to: to.kind,
          slot: kind.roles.indexOf(role),
          kind: only.kind,
        })
      }
    }
  }
  return lifts
}

function liftsOf(shapes: readonly Shape[]): GraphLift[] {
  const lifts: GraphLift[] = []
  for (const from of shapes) {
    const { levels } = from
    const last = levels[levels.length - 1]
    for (const to of shapes) {
      if (to === from) {
        continue
      }
      const target = to.levels
      const tail = target[target.length - 1]
      if (sameLevels(levels.slice(0, -1), target)) {
        lifts.push({ type: 'end', from: from.kind, to: to.kind })
        continue
      }
      const skipped = levels[levels.length - 2]
      if (
        last?.type === 'walk' &&
        skipped?.type === 'slot' &&
        tail?.type === 'union' &&
        target.length === levels.length - 1 &&
        sameLevels(levels.slice(0, -2), target.slice(0, -1)) &&
        tail.parts.some(
          part =>
            'each' in part &&
            part.each === skipped.slot &&
            part.walk.name === last.walk.name,
        )
      ) {
        lifts.push({ type: 'level', from: from.kind, to: to.kind })
        continue
      }
      if (
        last?.type === 'walk' &&
        tail?.type === 'reach' &&
        target.length === 2 &&
        levelKey(target[0]) === levelKey(levels[0]) &&
        tail.step === last.walk.step &&
        levels.slice(1, -1).every(level => level.type === 'slot')
      ) {
        const slots = levels
          .slice(1, -1)
          .flatMap(level => (level.type === 'slot' ? [level.slot] : []))
        const { walk } = last
        const rooted =
          hasPath(tail.roots, [...slots, walk.roots]) &&
          (!walk.rewrite ||
            hasPath(tail.roots, [...slots, walk.rewrite.slot, walk.rewrite.to]))
        if (rooted) {
          lifts.push({
            type: 'reach',
            from: from.kind,
            to: to.kind,
            slot: tail.reached,
            kind: tail.kind,
          })
        }
      }
    }
  }
  return lifts
}

const GONE = 255

/**
 * Cells by key in typed columns, as a Map would hold them but past the most
 * entries one can, iterated in the order a Map would iterate them.
 */
export class GraphCells {
  private as = new Int32Array(8)
  private bs = new Int32Array(8)
  private modes = new Uint8Array(8)
  private lists: (readonly number[])[] = []
  // Row + 1 per slot; 0 is empty, -1 a deleted row.
  private slots = new Int32Array(16)
  private rows = 0
  private live = 0
  private filled = 0

  constructor(
    private readonly paired: boolean,
    private readonly width: number,
  ) {}

  get size(): number {
    return this.live
  }

  private keyOf(row: number): number {
    const a = this.as[row] ?? 0
    return this.paired ? a * this.width + (this.bs[row] ?? 0) : a
  }

  private home(key: number, mask: number): number {
    const low = key >>> 0
    const high = (key / 4294967296) >>> 0
    return Math.imul(low ^ Math.imul(high, 0x27d4eb2d), 0x9e3779b1) & mask
  }

  private slotOf(key: number): number {
    const mask = this.slots.length - 1
    let slot = this.home(key, mask)
    let free = -1
    for (;;) {
      const at = this.slots[slot] ?? 0
      if (at === 0) {
        return free >= 0 ? -1 - free : -1 - slot
      }
      if (at < 0) {
        if (free < 0) {
          free = slot
        }
      } else if (this.keyOf(at - 1) === key) {
        return slot
      }
      slot = (slot + 1) & mask
    }
  }

  private cellAt(row: number): GraphCell {
    const mode = this.modes[row] ?? ALL
    return {
      a: this.as[row] ?? 0,
      b: this.bs[row] ?? -1,
      mode: mode === ONLY ? ONLY : mode === EXCEPT ? EXCEPT : ALL,
      list: this.lists[row] ?? NO_LIST,
    }
  }

  get(key: number): GraphCell | undefined {
    const slot = this.slotOf(key)
    return slot < 0 ? undefined : this.cellAt((this.slots[slot] ?? 0) - 1)
  }

  has(key: number): boolean {
    return this.slotOf(key) >= 0
  }

  set(key: number, cell: GraphCell): void {
    const slot = this.slotOf(key)
    if (slot >= 0) {
      const row = (this.slots[slot] ?? 0) - 1
      this.modes[row] = cell.mode
      this.lists[row] = cell.list.length ? cell.list : NO_LIST
      return
    }
    if (this.rows === this.as.length) {
      this.as = grown(this.as, new Int32Array(this.rows * 2))
      this.bs = grown(this.bs, new Int32Array(this.rows * 2))
      this.modes = grown(this.modes, new Uint8Array(this.rows * 2))
    }
    const row = this.rows++
    this.as[row] = cell.a
    this.bs[row] = cell.b
    this.modes[row] = cell.mode
    this.lists.push(cell.list.length ? cell.list : NO_LIST)
    const free = -1 - slot
    if (this.slots[free] === 0) {
      this.filled++
    }
    this.slots[free] = row + 1
    this.live++
    if (this.filled * 2 > this.slots.length) {
      this.rehash()
    }
  }

  delete(key: number): void {
    const slot = this.slotOf(key)
    if (slot < 0) {
      return
    }
    const row = (this.slots[slot] ?? 0) - 1
    this.modes[row] = GONE
    this.lists[row] = NO_LIST
    this.slots[slot] = -1
    this.live--
  }

  private rehash(): void {
    let length = this.slots.length
    while (this.live * 4 > length) {
      length *= 2
    }
    this.slots = new Int32Array(length)
    this.filled = 0
    const mask = length - 1
    for (let row = 0; row < this.rows; row++) {
      if (this.modes[row] === GONE) {
        continue
      }
      let slot = this.home(this.keyOf(row), mask)
      while (this.slots[slot] !== 0) {
        slot = (slot + 1) & mask
      }
      this.slots[slot] = row + 1
      this.filled++
    }
  }

  *values(): Generator<GraphCell> {
    for (let row = 0; row < this.rows; row++) {
      if (this.modes[row] !== GONE) {
        yield this.cellAt(row)
      }
    }
  }

  *[Symbol.iterator](): Generator<[number, GraphCell]> {
    for (let row = 0; row < this.rows; row++) {
      if (this.modes[row] !== GONE) {
        yield [this.keyOf(row), this.cellAt(row)]
      }
    }
  }
}

function grown<T extends Int32Array | Uint8Array>(from: T, to: T): T {
  to.set(from)
  return to
}

/**
 * Subjects of one kind as cells; `complemented`, every subject of the kind but
 * those, so an answer as large as the document stays the size of what it leaves out.
 */
export class GraphSubjectSet {
  constructor(
    readonly kind: string,
    readonly cells: GraphCells,
    readonly complemented = false,
  ) {}

  static empty(space: GraphSubjectSpace, kind: string): GraphSubjectSet {
    return new GraphSubjectSet(kind, space.cells(kind))
  }

  static universe(space: GraphSubjectSpace, kind: string): GraphSubjectSet {
    return new GraphSubjectSet(kind, space.cells(kind), true)
  }

  plain(): GraphSubjectSet {
    return this.complemented
      ? new GraphSubjectSet(this.kind, this.cells)
      : this
  }

  async size(space: GraphSubjectSpace, work: GraphQueryWork): Promise<number> {
    let total = 0
    for (const cell of this.cells.values()) {
      total += space.count(this.kind, cell)
    }
    return this.complemented
      ? (await space.universeSize(this.kind, work)) - total
      : total
  }

  async *paths(space: GraphSubjectSpace): AsyncGenerator<number[]> {
    const cells = this.complemented ? space.allBut(this) : this.plainCells()
    for await (const cell of cells) {
      for (const index of space.indices(this.kind, cell)) {
        yield space.pathOf(this.kind, cell, index)
      }
    }
  }

  private async *plainCells(): AsyncGenerator<GraphCell> {
    yield* this.cells.values()
  }
}

export class GraphSubjectSetBuilder {
  private readonly cells: GraphCells

  constructor(
    readonly space: GraphSubjectSpace,
    readonly kind: string,
  ) {
    this.cells = space.cells(kind)
  }

  add(
    a: number,
    b: number,
    mode: GraphPrefixMode,
    list: readonly number[],
  ): void {
    const key = this.space.key(this.kind, a, b)
    const known = this.cells.get(key)
    const cell = known
      ? combine(this.space, this.kind, known, { a, b, mode, list }, 'union')
      : normal(this.space, this.kind, { a, b, mode, list })
    if (cell) {
      this.cells.set(key, cell)
    } else {
      this.cells.delete(key)
    }
  }

  done(complemented = false): GraphSubjectSet {
    return new GraphSubjectSet(this.kind, this.cells, complemented)
  }
}

function normal(
  space: GraphSubjectSpace,
  kind: string,
  cell: GraphCell,
): GraphCell | undefined {
  const total = space.total(kind, cell.a)
  if (cell.mode === ONLY && !cell.list.length) {
    return undefined
  }
  if (cell.mode === ONLY && cell.list.length >= total) {
    return { ...cell, mode: ALL, list: [] }
  }
  if (cell.mode === EXCEPT) {
    if (!cell.list.length) {
      return { ...cell, mode: ALL, list: [] }
    }
    if (cell.list.length >= total) {
      return undefined
    }
  }
  if (cell.mode === ALL && total === 0) {
    return undefined
  }
  return cell
}

export type GraphSetOperation = 'union' | 'intersect' | 'except'

function complement(cell: GraphCell): GraphCell {
  switch (cell.mode) {
    case ALL:
      return { ...cell, mode: ONLY, list: [] }
    case ONLY:
      return { ...cell, mode: EXCEPT }
    case EXCEPT:
      return { ...cell, mode: ONLY }
  }
}

export function covers(cell: GraphCell, index: number): boolean {
  if (cell.mode === ALL) {
    return true
  }
  const listed = cell.list.includes(index)
  return cell.mode === ONLY ? listed : !listed
}

function combine(
  space: GraphSubjectSpace,
  kind: string,
  x: GraphCell,
  y: GraphCell,
  operation: GraphSetOperation,
): GraphCell | undefined {
  if (operation === 'except') {
    return combine(space, kind, x, complement(y), 'intersect')
  }
  const { a, b } = x
  const made = (mode: GraphPrefixMode, list: readonly number[]) =>
    normal(space, kind, { a, b, mode, list })
  const only = x.mode === ONLY ? x : y
  const except = x.mode === EXCEPT ? x : y
  if (operation === 'union') {
    if (x.mode === ALL || y.mode === ALL) {
      return made(ALL, [])
    }
    if (x.mode === ONLY && y.mode === ONLY) {
      return made(ONLY, union(x.list, y.list))
    }
    if (x.mode === EXCEPT && y.mode === EXCEPT) {
      return made(EXCEPT, intersect(x.list, y.list))
    }
    return made(EXCEPT, minus(except.list, only.list))
  }
  if (x.mode === ALL) {
    return made(y.mode, y.list)
  }
  if (y.mode === ALL) {
    return made(x.mode, x.list)
  }
  if (x.mode === ONLY && y.mode === ONLY) {
    return made(ONLY, intersect(x.list, y.list))
  }
  if (x.mode === EXCEPT && y.mode === EXCEPT) {
    return made(EXCEPT, union(x.list, y.list))
  }
  return made(ONLY, minus(only.list, except.list))
}

export function combineSets(
  space: GraphSubjectSpace,
  x: GraphSubjectSet,
  y: GraphSubjectSet,
  operation: GraphSetOperation,
  work: GraphQueryWork,
): GraphSubjectSet {
  if (x.kind !== y.kind) {
    throw new GraphSubjectsError(
      `Cannot combine ${x.kind} subjects with ${y.kind} subjects`,
    )
  }
  if (!x.complemented && !y.complemented) {
    return combineCells(space, x, y, operation, work)
  }
  const [a, b] = [x.plain(), y.plain()]
  const flip = (set: GraphSubjectSet) =>
    new GraphSubjectSet(set.kind, set.cells, true)
  const both = x.complemented && y.complemented
  switch (operation) {
    case 'union':
      return flip(
        both
          ? combineCells(space, a, b, 'intersect', work)
          : x.complemented
            ? combineCells(space, a, b, 'except', work)
            : combineCells(space, b, a, 'except', work),
      )
    case 'intersect':
      return both
        ? flip(combineCells(space, a, b, 'union', work))
        : x.complemented
          ? combineCells(space, b, a, 'except', work)
          : combineCells(space, a, b, 'except', work)
    case 'except':
      return both
        ? combineCells(space, b, a, 'except', work)
        : x.complemented
          ? flip(combineCells(space, a, b, 'union', work))
          : combineCells(space, a, b, 'intersect', work)
  }
}

function combineCells(
  space: GraphSubjectSpace,
  x: GraphSubjectSet,
  y: GraphSubjectSet,
  operation: GraphSetOperation,
  work: GraphQueryWork,
): GraphSubjectSet {
  const cells = space.cells(x.kind)
  for (const [key, cell] of x.cells) {
    work.step(1 + cell.list.length)
    const other = y.cells.get(key)
    if (!other) {
      if (operation !== 'intersect') {
        cells.set(key, cell)
      }
      continue
    }
    const made = combine(space, x.kind, cell, other, operation)
    if (made) {
      cells.set(key, made)
    }
  }
  if (operation === 'union') {
    for (const [key, cell] of y.cells) {
      work.step()
      if (!x.cells.has(key)) {
        cells.set(key, cell)
      }
    }
  }
  return new GraphSubjectSet(x.kind, cells)
}

/** The nodes that list `a` in the anchor's own slot, a level up. */
function parentsOf(space: GraphSubjectSpace, kind: string, a: number) {
  const { at } = space.shape(kind)
  const found = new Set<number>()
  const { flat, width, count } = space.prefixesOf(kind, a)
  for (let index = 0; index < count; index++) {
    found.add(flat[index * width + at - 1] ?? -1)
  }
  return [...found].sort((x, y) => x - y)
}

// Each source prefix names one target cell and prefix; ALL maps to ALL over
// every parent, as every target prefix comes from one source prefix.
function liftByPaths(
  space: GraphSubjectSpace,
  set: GraphSubjectSet,
  lift: GraphLift,
  fanOut: ((cell: GraphCell) => { a: number; b: number }[]) | undefined,
  work: GraphQueryWork,
): GraphSubjectSet {
  const out = new GraphSubjectSetBuilder(space, lift.to)
  const { at, paired } = space.shape(lift.to)
  for (const cell of set.cells.values()) {
    if (cell.mode === ALL && fanOut) {
      for (const { a, b } of fanOut(cell)) {
        work.step()
        out.add(a, b, ALL, [])
      }
      continue
    }
    const indices = space.indices(set.kind, cell)
    work.step(indices.length)
    const byTarget = new Map<number, { a: number; b: number; list: number[] }>()
    for (const index of indices) {
      for (const path of space.liftedPaths(
        lift,
        space.pathOf(set.kind, cell, index),
      )) {
        const a = path[at] ?? -1
        const b = paired ? (path[at + 1] ?? -1) : -1
        const key = space.key(lift.to, a, b)
        let entry = byTarget.get(key)
        if (!entry) {
          entry = { a, b, list: [] }
          byTarget.set(key, entry)
        }
        entry.list.push(space.prefixIndex(lift.to, a, path.slice(0, at)))
      }
    }
    for (const { a, b, list } of byTarget.values()) {
      out.add(a, b, ONLY, sortedUnique(list.filter(index => index >= 0)))
    }
  }
  return out.done()
}

// A target is in the lift of all but A unless every subject under it is in
// A, so the lift is all but the targets A covers, found by counting A under
// each.
async function liftComplement(
  space: GraphSubjectSpace,
  set: GraphSubjectSet,
  lift: GraphLift,
  work: GraphQueryWork,
): Promise<GraphSubjectSet> {
  if (lift.type !== 'end') {
    throw new GraphComplementError(
      `Lifting every ${set.kind} but some to ${lift.to}`,
    )
  }
  const sameAnchor = space.shape(set.kind).paired
  const under = (target: number, index: number) => space.countBelow(set.kind, lift.to, target, index)
  const tallies = new Map<number, { all: number; at: Map<number, number> }>()
  const tally = (target: number) => {
    let found = tallies.get(target)
    if (!found) {
      found = { all: 0, at: new Map() }
      tallies.set(target, found)
    }
    return found
  }
  for (const cell of set.cells.values()) {
    if (cell.mode === ALL) {
      const owners = sameAnchor ? [cell.a] : parentsOf(space, set.kind, cell.a)
      work.step(owners.length)
      for (const owner of owners) {
        tally(owner).all++
      }
      continue
    }
    const indices = space.indices(set.kind, cell)
    work.step(indices.length)
    for (const index of indices) {
      const prefix = space.prefixAt(set.kind, cell.a, index)
      const target = sameAnchor ? cell.a : (prefix[prefix.length - 1] ?? -1)
      const at = sameAnchor
        ? index
        : space.prefixIndex(lift.to, target, prefix.slice(0, -1))
      const counts = tally(target).at
      counts.set(at, (counts.get(at) ?? 0) + 1)
    }
  }
  const covered = new GraphSubjectSetBuilder(space, lift.to)
  for (const [target, { all, at }] of tallies) {
    const total = space.total(lift.to, target)
    work.step(total)
    const full: number[] = []
    for (let index = 0; index < total; index++) {
      if (all + (at.get(index) ?? 0) >= (await under(target, index))) {
        full.push(index)
      }
    }
    covered.add(target, -1, ONLY, full)
  }
  const { a: kind } = space.cellKinds(lift.to)
  for (const target of space.graph.block(kind)) {
    work.step()
    if (
      !tallies.has(target) &&
      space.total(lift.to, target) &&
      !(await under(target, 0))
    ) {
      covered.add(target, -1, ALL, [])
    }
  }
  return covered.done(true)
}

export async function lift(
  space: GraphSubjectSpace,
  set: GraphSubjectSet,
  step: GraphLift,
  work: GraphQueryWork,
): Promise<GraphSubjectSet> {
  if (set.complemented) {
    return liftComplement(space, set, step, work)
  }
  const from = space.shape(set.kind)
  switch (step.type) {
    case 'end': {
      if (from.paired) {
        const out = new GraphSubjectSetBuilder(space, step.to)
        for (const cell of set.cells.values()) {
          work.step(1 + cell.list.length)
          out.add(cell.a, -1, cell.mode, cell.list)
        }
        return out.done()
      }
      return liftByPaths(
        space,
        set,
        step,
        cell =>
          parentsOf(space, set.kind, cell.a).map(a => ({ a, b: -1 })),
        work,
      )
    }
    case 'level':
      return liftByPaths(
        space,
        set,
        step,
        cell =>
          parentsOf(space, set.kind, cell.a).map(a => ({ a, b: cell.b })),
        work,
      )
    case 'reach':
    case 'name':
      return liftByPaths(space, set, step, undefined, work)
  }
}

export async function liftTo(
  space: GraphSubjectSpace,
  set: GraphSubjectSet,
  to: string,
  work: GraphQueryWork,
): Promise<GraphSubjectSet> {
  const path = space.liftPath(set.kind, to)
  if (!path) {
    throw new GraphSubjectsError(`No lift takes ${set.kind} subjects to ${to}`)
  }
  let lifted = set
  for (const step of path) {
    lifted = await lift(space, lifted, step, work)
  }
  return lifted
}

/** The subject kinds one level below `kind`, by the lift that undoes them. */
export function lowerings(space: GraphSubjectSpace, kind: string): string[] {
  return space.lifts.flatMap(lift =>
    lift.type === 'end' && lift.to === kind ? [lift.from] : [],
  )
}

/**
 * The subjects one level below a set's: each cell's list in the next slot,
 * or what a walk reaches from it; `passed` hears each anchor walked.
 */
export async function lowerOne(
  space: GraphSubjectSpace,
  set: GraphSubjectSet,
  to: string,
  work: GraphQueryWork,
  passed: (anchor: number) => void = () => {},
): Promise<GraphSubjectSet> {
  if (set.complemented) {
    throw new GraphComplementError('Lowering a complemented set cell by cell')
  }
  if (!lowerings(space, set.kind).includes(to)) {
    throw new GraphSubjectsError(`${to} is no level below ${set.kind}`)
  }
  const out = new GraphSubjectSetBuilder(space, to)
  if (space.isPaired(to)) {
    if (!space.shape(to).fixedEnds) {
      throw new GraphSubjectsError(
        `What a ${to} pairs with its anchor depends on the path above it`,
      )
    }
    for (const cell of set.cells.values()) {
      passed(cell.a)
      const ends = await space.ends(
        to,
        cell.a,
        space.prefixAt(set.kind, cell.a, 0),
      )
      work.step(ends.length)
      for (const end of ends) {
        out.add(cell.a, end, cell.mode, cell.list)
      }
    }
    return out.done()
  }
  for (const cell of set.cells.values()) {
    const indices = space.indices(set.kind, cell)
    const prefixes = indices.map(index => [
      ...space.prefixAt(set.kind, cell.a, index),
      cell.a,
    ])
    for (const child of await space.index.listBelow(
      to,
      prefixes[0] ?? [cell.a],
    )) {
      work.step(1 + indices.length)
      const list = prefixes.map(prefix => space.prefixIndex(to, child, prefix))
      out.add(
        child,
        -1,
        ONLY,
        sortedUnique(list.filter(index => index >= 0)),
      )
    }
  }
  return out.done()
}

/** The subjects of `to` below a set, level by level. */
export async function lowerTo(
  space: GraphSubjectSpace,
  set: GraphSubjectSet,
  to: string,
  work: GraphQueryWork,
  passed?: (anchor: number) => void,
): Promise<GraphSubjectSet> {
  const path = space.liftPath(to, set.kind)
  if (!path?.every(step => step.type === 'end')) {
    throw new GraphSubjectsError(`${to} subjects are not below ${set.kind}`)
  }
  let lowered = set
  for (const step of path.reverse()) {
    lowered = await lowerOne(space, lowered, step.from, work, passed)
  }
  return lowered
}

