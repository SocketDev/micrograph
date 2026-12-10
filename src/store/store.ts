import { arrayUniq, sortedUniq } from '../util/arrays.js'
import { canonicalJson, compareCodeUnits } from '../util/canonical-json.js'
import {
  breaksW3d,
  breaksW4,
  classifyRichSBOMRecords,
  richSBOMHeaderBreak,
  richSBOMNodeBreak,
  richSBOMW3dBreak,
  richSBOMW3bBreaks,
} from '../format/core-rules.js'
import {
  RICH_SBOM_BLOCKS,
  RICH_SBOM_HEADER,
  RICH_SBOM_IDENTITY_FIELDS,
  RICH_SBOM_KINDS,
  isObject,
  isRichSBOMKind,
  richSBOMSlot,
  richSBOMSlots,
} from '../format/document.js'
import { IdTable, finishHash, hashInt, hashSeed } from '../util/int-list-index.js'
import { IntColumn } from '../util/int-column.js'
import { RankableEdges, rankInOrder } from '../util/refine-in-order.js'
import { forEachStronglyConnected } from '../util/sharing.js'
import { shouldYieldEventLoop, yieldEventLoop } from '../util/yield.js'

import type { RichSBOMBreak, RichSBOMNodeAccess } from '../format/core-rules.js'
import type {
  RichSBOM,
  RichSBOMArity,
  RichSBOMKind,
  RichSBOMSlot,
} from '../format/document.js'

// Edges are store nodes or, in a batch, refs it reserved.
export type RichSBOMNodeInput<P> =
  | { kind: 'producer'; tool: string; source?: string; workspaces: number[] }
  | { kind: 'workspace'; root: number; members: number[]; unreached?: number[] }
  | {
      kind: 'member'
      key: string
      package?: number
      dependencyGroups?: number[]
    }
  | {
      kind: 'dependencyGroup'
      name: string
      direct?: number[]
      replacements?: number[]
    }
  | {
      kind: 'dependency'
      member: number
      dependsOn?: number[]
      unresolved?: never
    }
  | {
      kind: 'dependency'
      package: number
      dependsOn?: number[]
      unresolved?: never
    }
  | { kind: 'dependency'; package: number; unresolved: true; dependsOn?: never }
  | { kind: 'replacement'; from: number; to: number }
  | { kind: 'package'; id: P }

type StoredInput = RichSBOMNodeInput<string>

const MODULE = 0
const PACKAGE = 1
const UNRESOLVED = 2

const ABSENT = -1

const KIND_INDEX = new Map<RichSBOMKind, number>(
  RICH_SBOM_KINDS.map((kind, index) => [kind, index]),
)
const PRODUCER = RICH_SBOM_KINDS.indexOf('producer')
const DEPENDENCY = RICH_SBOM_KINDS.indexOf('dependency')
const DEPENDS_ON = richSBOMSlot('dependency', 'dependsOn')

// `a` is a dependency's form or a node's first string, `b` its second.
type Row = {
  kind: RichSBOMKind
  a: number
  b: number
  slots: number[][]
}

type Tables = { [Kind in RichSBOMKind]: number[] }

function emptyTables(): Tables {
  return {
    producer: [],
    workspace: [],
    member: [],
    dependencyGroup: [],
    dependency: [],
    replacement: [],
    package: [],
  }
}

function dependencyForm(node: StoredInput): number {
  if ('member' in node) {
    return MODULE
  }
  return 'unresolved' in node && node.unresolved ? UNRESOLVED : PACKAGE
}

function slotsOfRow(kind: RichSBOMKind, a: number): readonly RichSBOMSlot[] {
  return richSBOMSlots(kind, a === MODULE)
}

// The pool holds each edge list as its length, then its targets.
class Rows implements RichSBOMNodeAccess {
  readonly kinds = new IntColumn()
  readonly a = new IntColumn()
  readonly b = new IntColumn()
  readonly edgeAt = new IntColumn()
  readonly pool = new IntColumn()
  // The index only finds alike rows, so no output depends on it; a seed per
  // store keeps a document from choosing its rows' slots.
  private readonly seed = hashSeed()

  get size(): number {
    return this.kinds.length
  }

  kindOf(row: number): RichSBOMKind {
    const kind = RICH_SBOM_KINDS[this.kinds.at(row)]
    if (!kind) {
      throw new Error(`No node ${row}`)
    }
    return kind
  }

  slotsOf(row: number): readonly RichSBOMSlot[] {
    return slotsOfRow(this.kindOf(row), this.a.at(row))
  }

  keyOf(node: number): number {
    return this.a.at(node)
  }

  // The caller pushes the row's edge lists next, in slot order.
  begin(kind: RichSBOMKind, a: number, b: number): number {
    this.edgeAt.push(this.pool.length)
    this.a.push(a)
    this.b.push(b)
    const index = KIND_INDEX.get(kind)
    if (index === undefined) {
      throw new Error(`No Rich SBOM kind ${String(kind)}`)
    }
    return this.kinds.push(index)
  }

  push(row: Row): number {
    const at = this.begin(row.kind, row.a, row.b)
    for (const targets of row.slots) {
      this.pool.push(targets.length)
      for (const target of targets) {
        this.pool.push(target)
      }
    }
    return at
  }

  truncate(size: number): void {
    if (size === this.size) {
      return
    }
    const end = this.edgeAt.at(size)
    for (const column of [this.kinds, this.a, this.b, this.edgeAt]) {
      column.truncate(size)
    }
    this.pool.truncate(end)
  }

  // Rows are written in turn, so a row's lists end where the next begins.
  private spanEnd(row: number): number {
    return row + 1 < this.size ? this.edgeAt.at(row + 1) : this.pool.length
  }

  forEachList(
    row: number,
    visit: (slot: number, from: number, to: number, pool: Int32Array) => void,
  ): void {
    const pool = this.pool.values
    const end = this.spanEnd(row)
    for (let at = this.edgeAt.at(row), slot = 0; at < end; slot++) {
      const from = at + 1
      at = from + (pool[at] ?? 0)
      visit(slot, from, at, pool)
    }
  }

  targetsOf(row: number, slot: number): Int32Array {
    let at = this.edgeAt.at(row)
    for (let skip = 0; skip < slot; skip++) {
      at += 1 + this.pool.at(at)
    }
    return this.pool.view(at + 1, at + 1 + this.pool.at(at))
  }

  hash(row: number): number {
    let hash = hashInt(this.seed, this.kinds.at(row))
    hash = hashInt(hash, this.a.at(row))
    hash = hashInt(hash, this.b.at(row))
    const pool = this.pool.values
    const end = this.spanEnd(row)
    for (let at = this.edgeAt.at(row); at < end; at++) {
      hash = hashInt(hash, pool[at] ?? 0)
    }
    return finishHash(hash)
  }

  same(x: number, y: number): boolean {
    if (
      this.kinds.at(x) !== this.kinds.at(y) ||
      this.a.at(x) !== this.a.at(y) ||
      this.b.at(x) !== this.b.at(y)
    ) {
      return false
    }
    const pool = this.pool.values
    const left = this.edgeAt.at(x)
    const right = this.edgeAt.at(y)
    const length = this.spanEnd(x) - left
    if (this.spanEnd(y) - right !== length) {
      return false
    }
    for (let at = 0; at < length; at++) {
      if (pool[left + at] !== pool[right + at]) {
        return false
      }
    }
    return true
  }

  rowAt(row: number): Row {
    const slots: number[][] = []
    this.forEachList(row, (_, from, to, pool) => {
      slots.push(Array.from(pool.subarray(from, to)))
    })
    const { a, b } = this
    return { kind: this.kindOf(row), a: a.at(row), b: b.at(row), slots }
  }
}

// A negative target `~at` names `cycle[at]`.
function cycleAccess(rows: Rows, cycle: readonly Row[]): RichSBOMNodeAccess {
  const row = (node: number) => {
    const found = cycle[~node]
    if (!found) {
      throw new Error(`No node ${node} in the cycle`)
    }
    return found
  }
  return {
    kindOf: node => (node < 0 ? row(node).kind : rows.kindOf(node)),
    slotsOf: node =>
      node < 0 ? slotsOfRow(row(node).kind, row(node).a) : rows.slotsOf(node),
    targetsOf: (node, slot) =>
      node < 0 ? (row(node).slots[slot] ?? []) : rows.targetsOf(node, slot),
    keyOf: node => (node < 0 ? row(node).a : rows.keyOf(node)),
  }
}

const CYCLIC_KINDS = (() => {
  const targetsOf = (kind: RichSBOMKind): RichSBOMKind[] =>
    [true, false].flatMap(module =>
      richSBOMSlots(kind, module).map(({ target }) => target),
    )
  const reached = (
    from: RichSBOMKind,
    step: (kind: RichSBOMKind) => RichSBOMKind[],
  ) => {
    const seen = new Set<RichSBOMKind>()
    const pending = step(from)
    for (let kind = pending.pop(); kind; kind = pending.pop()) {
      if (!seen.has(kind)) {
        seen.add(kind)
        for (const next of step(kind)) {
          pending.push(next)
        }
      }
    }
    return seen
  }
  const after = reached('dependency', targetsOf)
  const before = reached('dependency', kind =>
    RICH_SBOM_KINDS.filter(source => targetsOf(source).includes(kind)),
  )
  return new Set(
    RICH_SBOM_KINDS.filter(kind => after.has(kind) && before.has(kind)),
  )
})()

// Alike nodes on cycles share exactly identity and edges to acyclic kinds.
function cycleKey(
  row: Pick<Row, 'kind' | 'a' | 'b'>,
  targetsOf: (slot: number) => ArrayLike<number>,
): string {
  const { kind, a, b } = row
  const parts = [`${KIND_INDEX.get(kind) ?? 0},${a},${b}`]
  for (const [at, { target }] of slotsOfRow(kind, a).entries()) {
    parts.push(
      CYCLIC_KINDS.has(target) ? '*' : Array.from(targetsOf(at)).join(','),
    )
  }
  return parts.join('|')
}

function canonicalTargets(
  arity: RichSBOMArity,
  targets: readonly number[],
): number[] {
  return arity === 'set' ? sortedUniq(targets) : arrayUniq(targets)
}

export class RichSBOMRecordError extends Error {
  constructor(
    readonly rule:
      | RichSBOMBreak['rule']
      | 'E3'
      | 'W1'
      | 'W2'
      | 'W3b'
      | 'W5'
      | 'W8',
    message: string,
  ) {
    super(message)
  }
}

function isModuleDependency(node: RichSBOMNodeInput<unknown>): boolean {
  return node.kind === 'dependency' && 'member' in node
}

export function richSBOMInputSlots(
  node: RichSBOMNodeInput<unknown>,
): readonly RichSBOMSlot[] {
  return richSBOMSlots(node.kind, isModuleDependency(node))
}

export function richSBOMInputAccess(
  nodes: readonly (StoredInput | undefined)[],
): { access: RichSBOMNodeAccess; lists: (readonly number[])[][] } {
  const lists = nodes.map(node =>
    node
      ? richSBOMInputSlots(node).map(({ name }) => {
          const fields: { readonly [name: string]: unknown } = node
          const value = fields[name]
          if (typeof value === 'number') {
            return [value]
          }
          const entries: readonly unknown[] = Array.isArray(value) ? value : []
          return entries.filter(entry => typeof entry === 'number')
        })
      : [],
  )
  const nodeAt = (at: number) => {
    const node = nodes[at]
    if (!node) {
      throw new Error(`No node at ${at}`)
    }
    return node
  }
  const access: RichSBOMNodeAccess = {
    kindOf: at => nodeAt(at).kind,
    slotsOf: at => richSBOMInputSlots(nodeAt(at)),
    targetsOf: (at, slot) => lists[at]?.[slot] ?? [],
    keyOf: at => {
      const node = nodeAt(at)
      return node.kind === 'member'
        ? node.key
        : node.kind === 'dependencyGroup'
          ? node.name
          : undefined
    },
  }
  return { access, lists }
}

async function checkW3b(
  nodes: RichSBOMNodeAccess,
  size: number,
  tables: Pick<Tables, 'dependency' | 'workspace'>,
  positionOf: (node: number) => number | undefined,
): Promise<void> {
  const [broken] = await richSBOMW3bBreaks(
    nodes,
    size,
    tables.dependency,
    tables.workspace,
    1,
  )
  if (broken) {
    throw new RichSBOMRecordError(
      'W3b',
      `W3b: workspace record ${positionOf(broken.workspace)} reaches a ` +
        `module dependency on record ${positionOf(broken.member)}, which is ` +
        'none of its members',
    )
  }
}

/** Only the members §3 names are read. */
export function richSBOMNodeOf(
  record: unknown,
  at: number,
  refuseEmptyLists = false,
): StoredInput | undefined {
  if (!isObject(record)) {
    throw new RichSBOMRecordError('E3', `E3: record ${at} is no JSON object`)
  }
  if (!isRichSBOMKind(record['type'])) {
    return undefined
  }
  const fail = (member: string): never => {
    throw new RichSBOMRecordError(
      'W1',
      `Record ${at} has no ${member} as §3 gives it`,
    )
  }
  const text = (member: string): string => {
    const value = record[member]
    return typeof value === 'string' ? value : fail(member)
  }
  const position = (member: string): number => {
    const value = record[member]
    return typeof value === 'number' && Number.isInteger(value)
      ? value
      : fail(member)
  }
  const list = (member: string): number[] => {
    const value: unknown = record[member]
    if (value === undefined) {
      return []
    }
    if (!Array.isArray(value)) {
      return fail(member)
    }
    if (refuseEmptyLists && value.length === 0) {
      throw new RichSBOMRecordError('W5', `W5: record ${at} has no ${member}`)
    }
    const entries: unknown[] = value
    return entries.map(entry =>
      typeof entry === 'number' && Number.isInteger(entry)
        ? entry
        : fail(member),
    )
  }
  switch (record['type']) {
    case 'producer':
      return {
        kind: 'producer',
        tool: text('tool'),
        ...(record['source'] === undefined ? {} : { source: text('source') }),
        workspaces: list('workspaces'),
      }
    case 'workspace':
      return {
        kind: 'workspace',
        root: position('root'),
        members: list('members'),
        unreached: list('unreached'),
      }
    case 'member':
      return {
        kind: 'member',
        key: text('key'),
        ...(record['package'] === undefined
          ? {}
          : { package: position('package') }),
        dependencyGroups: list('dependencyGroups'),
      }
    case 'dependencyGroup':
      return {
        kind: 'dependencyGroup',
        name: text('name'),
        direct: list('direct'),
        replacements: list('replacements'),
      }
    case 'dependency': {
      if ('member' in record === 'package' in record) {
        throw new RichSBOMRecordError(
          'W2',
          `W2: record ${at} names exactly one of member and package`,
        )
      }
      if ('unresolved' in record) {
        if (
          record['unresolved'] !== true ||
          'member' in record ||
          'dependsOn' in record
        ) {
          throw new RichSBOMRecordError(
            'W2',
            `W2: record ${at} is unresolved only as a package dependency with no dependsOn`,
          )
        }
        return {
          kind: 'dependency',
          package: position('package'),
          unresolved: true,
        }
      }
      const dependsOn = list('dependsOn')
      return 'member' in record
        ? { kind: 'dependency', member: position('member'), dependsOn }
        : { kind: 'dependency', package: position('package'), dependsOn }
    }
    case 'replacement':
      return {
        kind: 'replacement',
        from: position('from'),
        to: position('to'),
      }
    case 'package':
      return { kind: 'package', id: text('id') }
  }
}

function checkHeader(doc: readonly unknown[]): void {
  const broken = richSBOMHeaderBreak(doc)
  if (broken) {
    throw new RichSBOMRecordError(
      broken.rule,
      `${broken.rule}: ${broken.detail}`,
    )
  }
}

const HEADER_TEXT = canonicalJson(RICH_SBOM_HEADER)

export async function* richSBOMChunks(
  records: AsyncIterable<string>,
  size: number,
): AsyncGenerator<string> {
  if (!Number.isInteger(size) || size < 2) {
    throw new RangeError(
      `Pieces of ${size} code units: a size is an integer of at least 2, to ` +
        'hold a surrogate pair',
    )
  }
  let buffer = ''
  const write = function* (text: string): Generator<string> {
    buffer += text
    while (buffer.length > size) {
      // A piece never ends inside a surrogate pair, so each encodes alone.
      const high = buffer.charCodeAt(size - 1)
      const cut = high >= 0xd800 && high <= 0xdbff ? size - 1 : size
      yield buffer.slice(0, cut)
      buffer = buffer.slice(cut)
    }
  }
  let first = true
  yield* write('[')
  for await (const text of records) {
    yield* write(`${first ? '' : ','}${text}`)
    first = false
  }
  yield* write(']')
  if (buffer) {
    yield buffer
  }
}

/** Only a batch adds cycles, and merges each whole. */
export class RichSBOMStore<P> {
  private readonly rows = new Rows()
  private readonly strings: string[] = []
  private readonly stringIds = new Map<string, number>()
  private readonly quoted: (string | undefined)[] = []
  private readonly index = new IdTable()
  private readonly cycles = new Map<string, number[]>()
  private readonly cycleOf = new Map<number, readonly number[]>()
  private readonly cycleKeys = new Map<
    readonly number[],
    Map<string, number[]>
  >()
  // Cycles of the nodes `load` added are not in `cycles`.
  private loaded = 0
  private readonly producerSet = new Set<number>()
  private numbered: Promise<RichSBOMNumbering> | undefined

  constructor(readonly idOf: (id: P) => string) {}

  get size(): number {
    return this.rows.size
  }

  kindOf(node: number): RichSBOMKind {
    return this.rows.kindOf(node)
  }

  isUnresolved(node: number): boolean {
    return (
      this.rows.kindOf(node) === 'dependency' &&
      this.rows.a.at(node) === UNRESOLVED
    )
  }

  add(node: RichSBOMNodeInput<P>): number {
    return this.addStored(this.stored(node))
  }

  /** @internal */
  stored(node: RichSBOMNodeInput<P>): StoredInput {
    return node.kind === 'package'
      ? { kind: 'package', id: this.idOf(node.id) }
      : node
  }

  private addStored(node: StoredInput): number {
    const size = this.size
    try {
      this.writeRow(this.rows, node, (kind, target, slot) => {
        this.checkTarget(node.kind, slot, kind, target, size)
        return target
      })
    } catch (error) {
      this.rows.truncate(size)
      throw error
    }
    return this.internLast(size)
  }

  batch(): RichSBOMBatch<P> {
    return new RichSBOMBatch(this)
  }

  // A commit interns a cycle across an await, so two at once could each add
  // one alike cycle.
  private committing: Promise<unknown> = Promise.resolve()

  /** @internal */
  serially<T>(run: () => Promise<T>): Promise<T> {
    const done = this.committing.then(run)
    this.committing = done.catch(() => undefined)
    return done
  }

  /**
   * Takes documents in §6's order. The numbering is `doc`'s own positions,
   * skipped records included.
   */
  static async load<P>(
    doc: readonly unknown[],
    idOf: (id: P) => string,
  ): Promise<{ store: RichSBOMStore<P>; numbering: RichSBOMNumbering }> {
    const store = new RichSBOMStore(idOf)
    const numbering = await store.addWritten(doc)
    return { store, numbering }
  }

  private async addWritten(doc: readonly unknown[]): Promise<RichSBOMNumbering> {
    checkHeader(doc)
    const { classes, outOfBlock } = classifyRichSBOMRecords(doc)
    // Overlay records are the overlays' to check.
    const first = outOfBlock.find(({ at }) => isRichSBOMKind(classes[at]))
    if (first) {
      throw new RichSBOMRecordError(
        'W11',
        `W11: record ${first.at}, ${first.detail}`,
      )
    }
    const nodeOfPosition = new Int32Array(doc.length).fill(-1)
    const positions: number[] = []
    for (const [at, kind] of classes.entries()) {
      if (isRichSBOMKind(kind)) {
        nodeOfPosition[at] = positions.push(at) - 1
      }
    }
    let at = 0
    const nodeOf = (kind: RichSBOMKind, target: number, slot: RichSBOMSlot) => {
      if (classes[target] !== kind) {
        throw new RichSBOMRecordError(
          'W1',
          `W1: record ${at} ${slot.name} names no ${kind} ${target}`,
        )
      }
      return nodeOfPosition[target] ?? -1
    }
    const tables = emptyTables()
    let modules = false
    for (at = 0; at < doc.length; at++) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const input = richSBOMNodeOf(doc[at], at, true)
      if (input === undefined) {
        continue
      }
      const node = this.writeRow(this.rows, input, nodeOf)
      const broken =
        richSBOMNodeBreak(this.rows, node) ??
        breaksW4(this.rows, node) ??
        (input.kind === 'member' ? breaksW3d(this.rows, node) : undefined)
      if (broken) {
        throw new RichSBOMRecordError(
          broken.rule,
          `${broken.rule}: ${broken.detail} (record ${at})`,
        )
      }
      const hash = this.rows.hash(node)
      const same = this.findNode(node, hash)
      if (same !== undefined) {
        throw new RichSBOMRecordError(
          'W8',
          `W8: record ${at} repeats record ${positions[same]}`,
        )
      }
      this.indexAdd(node, hash)
      tables[input.kind].push(node)
      modules ||= isModuleDependency(input)
    }
    if (modules) {
      await checkW3b(
        this.rows,
        positions.length,
        tables,
        node => positions[node],
      )
    }
    this.loaded = positions.length
    const dense = new RichSBOMNumbering(tables, positions.length)
    this.numbered = Promise.resolve(dense)
    const gapless = positions.every(
      (position, node) => position === dense.position(node),
    )
    return gapless
      ? dense
      : new RichSBOMNumbering(
          tables,
          positions.length,
          Int32Array.from(positions),
        )
  }

  /** Unlike `load`, takes records in any order. */
  async addDocument(doc: readonly unknown[]): Promise<void> {
    checkHeader(doc)
    const { classes } = classifyRichSBOMRecords(doc)
    const batch = this.batch()
    const refs = classes.map(kind =>
      isRichSBOMKind(kind) ? batch.reserve() : undefined,
    )
    const ref = (kind: RichSBOMKind, target: number): number => {
      const found = classes[target] === kind ? refs[target] : undefined
      if (found === undefined) {
        throw new RichSBOMRecordError('W1', `W1: no ${kind} ${target}`)
      }
      return found
    }
    const inputs: (StoredInput | undefined)[] = []
    const found: Pick<Tables, 'dependency' | 'workspace'> = {
      dependency: [],
      workspace: [],
    }
    let modules = false
    for (const [at, record] of doc.entries()) {
      const input = richSBOMNodeOf(record, at, true)
      inputs.push(input)
      const own = refs[at]
      if (input === undefined || own === undefined) {
        continue
      }
      if (input.kind === 'dependency' || input.kind === 'workspace') {
        found[input.kind].push(at)
      }
      modules ||= isModuleDependency(input)
      batch.defineStored(own, input, ref)
    }
    for (const [at, input] of inputs.entries()) {
      const broken =
        input?.kind === 'member'
          ? richSBOMW3dBreak(
              input.dependencyGroups ?? [],
              group => {
                const named = inputs[group]
                return named?.kind === 'dependencyGroup' ? named.name : group
              },
              (a, b) => canonicalJson(inputs[a]) === canonicalJson(inputs[b]),
            )
          : undefined
      if (broken) {
        throw new RichSBOMRecordError(
          broken.rule,
          `${broken.rule}: ${broken.detail} (record ${at})`,
        )
      }
    }
    if (modules) {
      await checkW3b(
        richSBOMInputAccess(inputs).access,
        doc.length,
        found,
        position => position,
      )
    }
    await batch.commit()
  }

  chunks(size = 1 << 16): AsyncGenerator<string> {
    return richSBOMChunks(this.records(), size)
  }

  async *records(): AsyncGenerator<string> {
    const numbering = await this.numbering()
    yield HEADER_TEXT
    for (const kind of RICH_SBOM_BLOCKS) {
      for (const node of numbering.table(kind)) {
        if (shouldYieldEventLoop()) {
          await yieldEventLoop()
        }
        yield this.nodeText(node, numbering)
      }
    }
  }

  async document(): Promise<RichSBOM> {
    const doc: RichSBOM = []
    for await (const text of this.records()) {
      doc.push(JSON.parse(text))
    }
    return doc
  }

  private string(text: string): number {
    let id = this.stringIds.get(text)
    if (id === undefined) {
      id = this.strings.push(text) - 1
      this.stringIds.set(text, id)
    }
    return id
  }

  private text(id: number): string {
    const text = this.strings[id]
    if (text === undefined) {
      throw new Error(`No string ${id}`)
    }
    return text
  }

  writeRow(
    rows: Rows,
    node: StoredInput,
    to: (kind: RichSBOMKind, target: number, slot: RichSBOMSlot) => number,
  ): number {
    const module = node.kind === 'dependency' && 'member' in node
    if (node.kind === 'dependency' && module === 'package' in node) {
      throw new Error(
        'W2: a dependency names exactly one of member and package',
      )
    }
    const fields: { readonly [name: string]: unknown } = node
    const [a = ABSENT, b = ABSENT] = RICH_SBOM_IDENTITY_FIELDS[node.kind].map(
      name => {
        const value = fields[name]
        return typeof value === 'string' ? this.string(value) : ABSENT
      },
    )
    const row = rows.begin(
      node.kind,
      node.kind === 'dependency' ? dependencyForm(node) : a,
      b,
    )
    const { pool } = rows
    for (const slot of richSBOMSlots(node.kind, module)) {
      const value = fields[slot.name]
      const targets: readonly unknown[] = Array.isArray(value)
        ? value
        : value === undefined
          ? []
          : [value]
      if (slot.arity === 'one' && targets.length !== 1) {
        throw new Error(`${node.kind} has no ${slot.name}`)
      }
      pool.push(targets.length)
      for (const target of targets) {
        if (typeof target !== 'number') {
          throw new Error(
            `${node.kind} ${slot.name} names no node ${String(target)}`,
          )
        }
        pool.push(to(slot.target, target, slot))
      }
    }
    return row
  }

  /** @internal */
  checkTarget(
    from: RichSBOMKind,
    slot: RichSBOMSlot,
    expected: RichSBOMKind,
    target: number,
    size = this.size,
  ): void {
    if (!Number.isInteger(target) || target < 0 || target >= size) {
      throw new Error(`${from} ${slot.name} names no node ${target}`)
    }
    const kind = this.kindOf(target)
    if (kind !== expected) {
      throw new Error(`${from} ${slot.name} names a ${kind}`)
    }
  }

  internRow(rows: Rows, row: number, to: (target: number) => number): number {
    const node = this.rows.begin(
      rows.kindOf(row),
      rows.a.at(row),
      rows.b.at(row),
    )
    try {
      rows.forEachList(row, (_, from, end, pool) => {
        this.rows.pool.push(end - from)
        for (let at = from; at < end; at++) {
          this.rows.pool.push(to(pool[at] ?? 0))
        }
      })
    } catch (error) {
      this.rows.truncate(node)
      throw error
    }
    return this.internLast(node)
  }

  // Drops the last row when an alike node exists.
  private internLast(node: number): number {
    const broken = richSBOMNodeBreak(this.rows, node)
    if (broken) {
      this.rows.truncate(node)
      throw new RichSBOMRecordError(
        broken.rule,
        `${broken.rule}: ${broken.detail}`,
      )
    }
    this.canonicalize(node)
    const hash = this.rows.hash(node)
    const found = this.findNode(node, hash)
    if (found !== undefined) {
      this.rows.truncate(node)
      return found
    }
    this.numbered = undefined
    this.indexAdd(node, hash)
    return node
  }

  private canonicalize(node: number): void {
    if (!breaksW4(this.rows, node)) {
      return
    }
    const lists = this.rows
      .slotsOf(node)
      .map((slot, at) =>
        canonicalTargets(slot.arity, Array.from(this.rows.targetsOf(node, at))),
      )
    this.rows.pool.truncate(this.rows.edgeAt.at(node))
    for (const targets of lists) {
      this.rows.pool.push(targets.length)
      for (const target of targets) {
        this.rows.pool.push(target)
      }
    }
  }

  async internCycle(text: string, rows: readonly Row[]): Promise<number[]> {
    if (this.loaded > 0) {
      throw new Error('A loaded store takes no cycles')
    }
    const access = cycleAccess(this.rows, rows)
    for (const at of rows.keys()) {
      const broken = richSBOMNodeBreak(access, ~at)
      if (broken) {
        throw new RichSBOMRecordError(
          broken.rule,
          `${broken.rule}: ${broken.detail}`,
        )
      }
    }
    const found = this.cycles.get(text) ?? (await this.alikeCycle(rows))
    if (found) {
      this.cycles.set(text, found)
      return found
    }
    const keys = new Map<string, number[]>()
    const base = this.size
    const nodes = rows.map((_, at) => base + at)
    for (const row of rows) {
      const node = this.rows.push({
        ...row,
        slots: slotsOfRow(row.kind, row.a).map((slot, at) =>
          canonicalTargets(
            slot.arity,
            (row.slots[at] ?? []).map(target =>
              target < 0 ? (nodes[~target] ?? 0) : target,
            ),
          ),
        ),
      })
      this.indexAdd(node, this.rows.hash(node))
      this.cycleOf.set(node, nodes)
      const key = cycleKey(row, at => this.targetsOf(node, at))
      const alike = keys.get(key)
      if (alike) {
        alike.push(node)
      } else {
        keys.set(key, [node])
      }
    }
    this.cycleKeys.set(nodes, keys)
    this.numbered = undefined
    this.cycles.set(text, nodes)
    return nodes
  }

  // A cycle's text names the stored nodes it points at, so it never matches a
  // stored cycle it points into; those are compared node by node here.
  private async alikeCycle(
    rows: readonly Row[],
  ): Promise<number[] | undefined> {
    const into = new Set<readonly number[]>()
    for (const row of rows) {
      for (const target of row.slots.flat()) {
        const cycle = target < 0 ? undefined : this.cycleOf.get(target)
        if (cycle) {
          into.add(cycle)
        }
      }
    }
    if (!into.size) {
      return undefined
    }
    const candidates = rows.map(row => {
      const key = cycleKey(row, at => row.slots[at] ?? [])
      const alike = new Set<number>()
      for (const cycle of into) {
        for (const node of this.cycleKeys.get(cycle)?.get(key) ?? []) {
          alike.add(node)
        }
      }
      return alike
    })
    // The rows are one cycle, so if one has no alike stored node, none has.
    if (candidates.some(alike => !alike.size)) {
      return undefined
    }
    const stored: number[] = []
    const local = new Map<number, number>()
    for (const nodes of candidates) {
      for (const node of nodes) {
        if (!local.has(node)) {
          local.set(node, rows.length + stored.push(node) - 1)
        }
      }
    }
    const value = (target: number) =>
      target < 0 ? ~target : (local.get(target) ?? ~target)
    const edges = new RankableEdges()
    const identity: number[][] = []
    for (const row of rows) {
      const slots = slotsOfRow(row.kind, row.a)
      for (const [at, targets] of row.slots.entries()) {
        edges.list(slots[at]?.arity !== 'set', targets.map(value))
      }
      edges.endNode()
      identity.push([KIND_INDEX.get(row.kind) ?? 0, row.a, row.b])
    }
    for (const node of stored) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const slots = this.rows.slotsOf(node)
      this.rows.forEachList(node, (slot, from, to, pool) => {
        edges.list(
          slots[slot]?.arity !== 'set',
          Array.from(pool.subarray(from, to), value),
        )
      })
      edges.endNode()
      identity.push([
        this.rows.kinds.at(node),
        this.rows.a.at(node),
        this.rows.b.at(node),
      ])
    }
    const rank = await rankInOrder({
      size: identity.length,
      ...edges.arrays(),
      compareFirst: (x, y) => {
        const left = identity[x] ?? []
        const right = identity[y] ?? []
        for (const [at, field] of left.entries()) {
          const difference = field - (right[at] ?? 0)
          if (difference) {
            return difference
          }
        }
        return 0
      },
    })
    const storedOfRank = new Map<number, number>()
    for (const [at, node] of stored.entries()) {
      storedOfRank.set(rank[rows.length + at] ?? 0, node)
    }
    const alike: number[] = []
    for (const at of rows.keys()) {
      const node = storedOfRank.get(rank[at] ?? 0)
      if (node !== undefined) {
        alike.push(node)
      }
    }
    if (!alike.length) {
      return undefined
    }
    if (alike.length < rows.length) {
      throw new Error('A cycle is alike to stored nodes in part')
    }
    return alike
  }

  read<Q>(node: number, parse: (id: string) => Q): RichSBOMNodeInput<Q> {
    const kind = this.kindOf(node)
    const a = this.rows.a.at(node)
    const b = this.rows.b.at(node)
    const list = (name: string) =>
      Array.from(this.targetsOf(node, richSBOMSlot(kind, name)))
    const one = (name: string) => {
      const [target] = this.targetsOf(node, richSBOMSlot(kind, name))
      if (target === undefined) {
        throw new Error(`Node ${node} has no ${name}`)
      }
      return target
    }
    switch (kind) {
      case 'producer':
        return {
          kind,
          tool: this.text(a),
          ...(b === ABSENT ? {} : { source: this.text(b) }),
          workspaces: list('workspaces'),
        }
      case 'workspace':
        return {
          kind,
          root: one('root'),
          members: list('members'),
          unreached: list('unreached'),
        }
      case 'member': {
        const [pkg] = list('package')
        return {
          kind,
          key: this.text(a),
          ...(pkg === undefined ? {} : { package: pkg }),
          dependencyGroups: list('dependencyGroups'),
        }
      }
      case 'dependency': {
        // Every form keeps its subject where a package dependency's is.
        const subject = one('package')
        if (a === UNRESOLVED) {
          return { kind, package: subject, unresolved: true }
        }
        const dependsOn = list('dependsOn')
        return a === MODULE
          ? { kind, member: subject, dependsOn }
          : { kind, package: subject, dependsOn }
      }
      case 'dependencyGroup':
        return {
          kind,
          name: this.text(a),
          direct: list('direct'),
          replacements: list('replacements'),
        }
      case 'replacement':
        return { kind, from: one('from'), to: one('to') }
      case 'package':
        return { kind, id: parse(this.text(a)) }
    }
  }

  identity(node: number, name: string): string | undefined {
    const column = RICH_SBOM_IDENTITY_FIELDS[this.kindOf(node)].indexOf(name)
    const id =
      column === 0
        ? this.rows.a.at(node)
        : column === 1
          ? this.rows.b.at(node)
          : ABSENT
    return id === ABSENT ? undefined : this.text(id)
  }

  readStored(node: number): StoredInput {
    return this.read(node, id => id)
  }

  targetsOf(node: number, slot: number): Int32Array {
    return this.rows.targetsOf(node, slot)
  }

  // `node` itself is not indexed yet.
  private findNode(node: number, hash: number): number | undefined {
    return this.index.find(hash, found => this.rows.same(found, node))
  }

  private indexAdd(node: number, hash: number): void {
    if (this.rows.kinds.at(node) === PRODUCER) {
      this.producerSet.add(node)
    }
    this.index.insert(node, hash)
  }

  numbering(): Promise<RichSBOMNumbering> {
    this.numbered ??= this.number()
    return this.numbered
  }

  private async reachable(
    starts: readonly number[],
  ): Promise<{ reached: number[]; local: Int32Array }> {
    const reached: number[] = []
    const local = new Int32Array(this.size).fill(-1)
    const pending = [...starts]
    for (let node = pending.pop(); node !== undefined; node = pending.pop()) {
      if (local[node] !== -1) {
        continue
      }
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      local[node] = reached.push(node) - 1
      this.rows.forEachList(node, (_, from, to, pool) => {
        for (let at = from; at < to; at++) {
          pending.push(pool[at] ?? 0)
        }
      })
    }
    return { reached, local }
  }

  async addStore<Q>(
    other: RichSBOMStore<Q>,
  ): Promise<(node: number) => number> {
    const { reached, local } = await other.reachable([...other.producerSet])
    const batch = this.batch()
    const refs = reached.map(() => batch.reserve())
    const ref = (node: number) => {
      const found = refs[local[node] ?? -1]
      if (found === undefined) {
        throw new Error(`Node ${node} is not reached`)
      }
      return found
    }
    const strings = new Int32Array(other.strings.length).fill(-1)
    const string = (id: number) => {
      if (id === ABSENT) {
        return ABSENT
      }
      let found = strings[id] ?? -1
      if (found < 0) {
        found = this.string(other.text(id))
        strings[id] = found
      }
      return found
    }
    for (const node of reached) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const { a, b } = other.rows
      const fields = RICH_SBOM_IDENTITY_FIELDS[other.kindOf(node)].length
      batch.copyRow(
        ref(node),
        other.rows,
        node,
        fields > 0 ? string(a.at(node)) : a.at(node),
        fields > 1 ? string(b.at(node)) : b.at(node),
        ref,
      )
    }
    const resolve = await batch.commit()
    return node => resolve(ref(node))
  }

  private async number(): Promise<RichSBOMNumbering> {
    const producers = [...this.producerSet]
    const { reached, local } = await this.reachable(producers)
    const edges = new RankableEdges()
    for (const node of reached) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const slots = this.rows.slotsOf(node)
      this.rows.forEachList(node, (slot, from, to, pool) => {
        for (let at = from; at < to; at++) {
          edges.target(local[pool[at] ?? 0] ?? 0)
        }
        edges.endList(slots[slot]?.arity !== 'set')
      })
      edges.endNode()
    }
    const textRank = await this.textRanks()
    const compareText = (x: number, y: number) => {
      if (x === y) {
        return 0
      }
      if (x === ABSENT || y === ABSENT) {
        return x === ABSENT ? -1 : 1
      }
      return (textRank[x] ?? 0) - (textRank[y] ?? 0)
    }
    const rank = await rankInOrder({
      size: reached.length,
      ...edges.arrays(),
      compareFirst: (x, y) => {
        const left = reached[x] ?? 0
        const right = reached[y] ?? 0
        const kinds = this.rows.kinds.at(left) - this.rows.kinds.at(right)
        if (kinds) {
          return kinds
        }
        if (this.rows.kinds.at(left) === DEPENDENCY) {
          return (
            Number(this.rows.a.at(left) === UNRESOLVED) -
            Number(this.rows.a.at(right) === UNRESOLVED)
          )
        }
        const fields = RICH_SBOM_IDENTITY_FIELDS[this.kindOf(left)]
        for (const [at, column] of [this.rows.a, this.rows.b].entries()) {
          const order =
            at < fields.length
              ? compareText(column.at(left), column.at(right))
              : 0
          if (order) {
            return order
          }
        }
        return 0
      },
    })
    const byRank = reached
      .map((_, at) => at)
      .sort((x, y) => (rank[x] ?? 0) - (rank[y] ?? 0))
    const tables = emptyTables()
    for (const at of byRank) {
      const node = reached[at] ?? 0
      const kind = this.kindOf(node)
      if (kind !== 'dependency') {
        tables[kind].push(node)
      }
    }
    const rankOf = (node: number) => rank[local[node] ?? 0] ?? 0
    const inRank = (nodes: ArrayLike<number>) =>
      Array.from(nodes).sort((x, y) => rankOf(x) - rankOf(y))
    const dependencies = await this.childrenFirst(tables, inRank)
    const numbered = new Uint8Array(this.size)
    for (const node of dependencies) {
      numbered[node] = 1
    }
    for (const node of reached) {
      if (this.kindOf(node) === 'dependency' && !numbered[node]) {
        throw new Error(
          `W3b, W13: dependency ${node} is reached through no workspace's groups or unreached`,
        )
      }
    }
    tables.dependency = dependencies
    return new RichSBOMNumbering(tables, this.size)
  }

  private async childrenFirst(
    tables: Tables,
    inRank: (nodes: ArrayLike<number>) => number[],
  ): Promise<number[]> {
    const slot = richSBOMSlot
    const workspaces = slot('producer', 'workspaces')
    const members = slot('workspace', 'members')
    const unreached = slot('workspace', 'unreached')
    const groups = slot('member', 'dependencyGroups')
    const direct = slot('dependencyGroup', 'direct')
    const replacements = slot('dependencyGroup', 'replacements')
    const to = slot('replacement', 'to')
    const roots: number[] = []
    for (const producer of tables.producer) {
      for (const workspace of inRank(this.targetsOf(producer, workspaces))) {
        for (const member of this.targetsOf(workspace, members)) {
          for (const group of this.targetsOf(member, groups)) {
            for (const entry of this.targetsOf(group, direct)) {
              roots.push(entry)
            }
            for (const replacement of inRank(
              this.targetsOf(group, replacements),
            )) {
              for (const entry of this.targetsOf(replacement, to)) {
                roots.push(entry)
              }
            }
          }
        }
        for (const dependency of inRank(this.targetsOf(workspace, unreached))) {
          roots.push(dependency)
        }
      }
    }
    // Vertex 0 points at the roots; vertex v > 0 is dependency v - 1.
    const dependencies: number[] = []
    const vertexOf = new Int32Array(this.size).fill(-1)
    const start = new IntColumn()
    const targets = new IntColumn()
    const point = (nodes: readonly number[]) => {
      for (const node of nodes) {
        let vertex = vertexOf[node] ?? -1
        if (vertex < 0) {
          vertex = dependencies.push(node)
          vertexOf[node] = vertex
        }
        targets.push(vertex)
      }
      start.push(targets.length)
    }
    start.push(0)
    point(roots)
    for (let at = 0; at < dependencies.length; at++) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      point(inRank(this.targetsOf(dependencies[at] ?? 0, DEPENDS_ON)))
    }
    const numbered: number[] = []
    await forEachStronglyConnected(
      {
        start: start.view(0, start.length),
        targets: targets.view(0, targets.length),
      },
      members => {
        const nodes = members
          .filter(member => member !== 0)
          .map(member => dependencies[member - 1] ?? 0)
        for (const entry of inRank(nodes)) {
          numbered.push(entry)
        }
      },
    )
    return numbered
  }

  private async textRanks(): Promise<Int32Array> {
    const order = Array.from(this.strings.keys())
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    order.sort((x, y) => {
      return compareCodeUnits(this.strings[x] ?? '', this.strings[y] ?? '')
    })
    const rank = new Int32Array(order.length)
    for (const [at, id] of order.entries()) {
      rank[id] = at
    }
    return rank
  }

  private quotedText(id: number): string {
    let quoted = this.quoted[id]
    if (quoted === undefined) {
      quoted = JSON.stringify(this.text(id))
      this.quoted[id] = quoted
    }
    return quoted
  }

  private nodeText(node: number, numbering: RichSBOMNumbering): string {
    const kind = this.kindOf(node)
    const columns = [this.rows.a.at(node), this.rows.b.at(node)]
    const lists: [number, number][] = []
    this.rows.forEachList(node, (_, from, to) => {
      lists.push([from, to])
    })
    const pool = this.rows.pool.values
    let out = '{'
    for (const field of fieldsOf(kind, columns[0] ?? ABSENT)) {
      let value: string | undefined
      if (field.constant !== undefined) {
        value = field.constant
      } else if (field.column !== undefined) {
        const id = columns[field.column] ?? ABSENT
        value = id === ABSENT ? undefined : this.quotedText(id)
      } else {
        const [from = 0, to = 0] = lists[field.slot ?? 0] ?? []
        if (field.arity === 'one' || field.arity === 'optional') {
          value =
            to > from ? String(numbering.position(pool[from] ?? 0)) : undefined
        } else if (to > from) {
          const targets = new Array<number>(to - from)
          for (let at = from; at < to; at++) {
            targets[at - from] = numbering.position(pool[at] ?? 0)
          }
          if (field.arity === 'set') {
            targets.sort((x, y) => x - y)
          }
          value = `[${targets.join(',')}]`
        }
      }
      if (value !== undefined) {
        out += `${out.length > 1 ? ',' : ''}${field.quoted}:${value}`
      }
    }
    return `${out}}`
  }
}

type Field = {
  name: string
  quoted: string
  constant?: string
  column?: number
  slot?: number
  arity?: RichSBOMArity
}

const FIELDS = new Map<string, readonly Field[]>()

// A node's members in code-unit order, so its text is canonical JSON.
function fieldsOf(kind: RichSBOMKind, a: number): readonly Field[] {
  const form = kind === 'dependency' ? a : ABSENT
  const key = `${kind}:${form}`
  let fields = FIELDS.get(key)
  if (!fields) {
    const module = form === MODULE
    const type: Field = {
      name: 'type',
      quoted: JSON.stringify('type'),
      constant: JSON.stringify(kind),
    }
    const unresolved: Field = {
      name: 'unresolved',
      quoted: JSON.stringify('unresolved'),
      constant: 'true',
    }
    fields = [
      type,
      ...(form === UNRESOLVED ? [unresolved] : []),
      ...RICH_SBOM_IDENTITY_FIELDS[kind].map((name, column) => ({
        name,
        quoted: JSON.stringify(name),
        column,
      })),
      ...richSBOMSlots(kind, module).map(({ name, arity }, slot) => ({
        name,
        quoted: JSON.stringify(name),
        slot,
        arity,
      })),
    ].sort(({ name: x }, { name: y }) => compareCodeUnits(x, y))
    FIELDS.set(key, fields)
  }
  return fields
}

export async function composeRichSBOMs<P>(
  idOf: (id: P) => string,
  ...stores: RichSBOMStore<P>[]
): Promise<RichSBOMStore<P>> {
  const composed = new RichSBOMStore(idOf)
  for (const store of stores) {
    await composed.addStore(store)
  }
  return composed
}

export class RichSBOMNumbering {
  private readonly positions: Int32Array
  readonly end: number

  constructor(
    private readonly tables: Tables,
    size: number,
    // A loaded document's own positions, which skipped records leave gaps in.
    documentPositions?: Int32Array,
  ) {
    if (documentPositions) {
      this.positions = documentPositions
      this.end = documentPositions.reduce((end, at) => Math.max(end, at + 1), 1)
      return
    }
    this.positions = new Int32Array(size).fill(-1)
    let start = 1
    for (const kind of RICH_SBOM_BLOCKS) {
      const nodes = this.table(kind)
      for (const [at, node] of nodes.entries()) {
        if (this.positions[node] !== -1) {
          throw new Error(`Node ${node} has two positions`)
        }
        this.positions[node] = start + at
      }
      start += nodes.length
    }
    this.end = start
  }

  table(kind: RichSBOMKind): readonly number[] {
    return this.tables[kind]
  }

  nodeAt(position: number): number | undefined {
    if (!this.nodes) {
      this.nodes = new Int32Array(this.end).fill(-1)
      for (const [node, at] of this.positions.entries()) {
        if (at >= 0) {
          this.nodes[at] = node
        }
      }
    }
    const node = Number.isInteger(position) ? this.nodes[position] : undefined
    return node === undefined || node < 0 ? undefined : node
  }

  private nodes: Int32Array | undefined

  position(node: number): number {
    const at = this.positionOf(node)
    if (at === undefined) {
      throw new Error(`Node ${node} is not numbered`)
    }
    return at
  }

  node(position: number): number {
    const node = this.nodeAt(position)
    if (node === undefined) {
      throw new Error(`No node at ${position}`)
    }
    return node
  }

  positionsOf(nodes: readonly number[], positions: number[]): boolean {
    for (let at = 0; at < nodes.length; at++) {
      const position = this.positionOf(nodes[at] ?? -1)
      if (position === undefined) {
        return false
      }
      positions[at] = position
    }
    return true
  }

  positionOf(node: number): number | undefined {
    const at = this.positions[node] ?? -1
    return at < 0 ? undefined : at
  }
}

export class RichSBOMBatch<P> {
  private readonly rows = new Rows()
  // -1 until the ref is defined.
  private readonly rowOfRef = new IntColumn()
  private committed = false

  constructor(private readonly store: RichSBOMStore<P>) {}

  reserve(): number {
    this.writable()
    return ~this.rowOfRef.push(-1)
  }

  define(ref: number, node: RichSBOMNodeInput<P>): void {
    this.defineStored(ref, this.store.stored(node))
  }

  /** @internal */
  defineStored(
    ref: number,
    node: StoredInput,
    to: (kind: RichSBOMKind, target: number) => number = (kind, target) => {
      if ((target | 0) !== target) {
        throw new Error(`${node.kind} names no ${kind} ${target}`)
      }
      return target
    },
  ): void {
    this.defineRow(ref, () => this.store.writeRow(this.rows, node, to))
  }

  /** @internal */
  copyRow(
    ref: number,
    rows: Rows,
    row: number,
    a: number,
    b: number,
    to: (target: number) => number,
  ): void {
    this.defineRow(ref, () => {
      const copy = this.rows.begin(rows.kindOf(row), a, b)
      rows.forEachList(row, (_, from, end, pool) => {
        this.rows.pool.push(end - from)
        for (let at = from; at < end; at++) {
          this.rows.pool.push(to(pool[at] ?? 0))
        }
      })
      return copy
    })
  }

  private defineRow(ref: number, write: () => number): void {
    this.writable()
    const at = ~ref
    if (at < 0 || at >= this.rowOfRef.length || this.rowOfRef.at(at) >= 0) {
      throw new Error(`Ref ${ref} is not reserved or already defined`)
    }
    const size = this.rows.size
    try {
      this.rowOfRef.set(at, write())
    } catch (error) {
      this.rows.truncate(size)
      throw error
    }
  }

  add(node: RichSBOMNodeInput<P>): number {
    const ref = this.reserve()
    this.define(ref, node)
    return ref
  }

  commit(): Promise<(ref: number) => number> {
    this.writable()
    this.committed = true
    return this.store.serially(() => this.commitNow())
  }

  private writable(): void {
    if (this.committed) {
      throw new Error('The batch is committed')
    }
  }

  private async commitNow(): Promise<(ref: number) => number> {
    const refs = this.rowOfRef.length
    const start = new Int32Array(refs + 1)
    for (let ref = 0; ref < refs; ref++) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const row = this.rowOfRef.at(ref)
      if (row < 0) {
        throw new Error(`Ref ${~ref} is not defined`)
      }
      const kind = this.rows.kindOf(row)
      const slots = this.rows.slotsOf(row)
      let inside = 0
      this.rows.forEachList(row, (at, from, to, pool) => {
        const slot = slots[at]
        if (!slot) {
          throw new Error(`${kind} has no slot ${at}`)
        }
        for (let index = from; index < to; index++) {
          const target = pool[index] ?? 0
          if (target >= 0) {
            this.store.checkTarget(kind, slot, slot.target, target)
            continue
          }
          inside++
          const named = ~target < refs ? this.rowOfRef.at(~target) : -1
          const found = named < 0 ? undefined : this.rows.kindOf(named)
          if (found !== slot.target) {
            throw new Error(
              `${kind} ${slot.name} names a ${found ?? 'no node'}`,
            )
          }
        }
      })
      start[ref + 1] = (start[ref] ?? 0) + inside
    }
    const targets = new Int32Array(start[refs] ?? 0)
    let filled = 0
    for (let ref = 0; ref < refs; ref++) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      this.rows.forEachList(this.rowOfRef.at(ref), (_, from, to, pool) => {
        for (let at = from; at < to; at++) {
          const target = pool[at] ?? 0
          if (target < 0) {
            targets[filled++] = ~target
          }
        }
      })
    }
    const members = new IntColumn()
    const ends = new IntColumn()
    await forEachStronglyConnected({ start, targets }, component => {
      for (const member of component) {
        members.push(member)
      }
      ends.push(members.length)
    })
    const resolved = new Int32Array(refs).fill(-1)
    const resolve = (target: number) => {
      if (target >= 0) {
        return target
      }
      const node = resolved[~target] ?? -1
      if (node < 0) {
        throw new Error(`Ref ${target} is not committed yet`)
      }
      return node
    }
    for (let component = 0, from = 0; component < ends.length; component++) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const to = ends.at(component)
      const first = members.at(from)
      let cyclic = to - from > 1
      for (
        let at = start[first] ?? 0;
        !cyclic && at < (start[first + 1] ?? 0);
        at++
      ) {
        cyclic = targets[at] === first
      }
      if (cyclic) {
        const cycle = Array.from(members.view(from, to))
        const nodes = await this.internCycle(cycle, resolve)
        for (const [at, member] of cycle.entries()) {
          resolved[member] = nodes[at] ?? -1
        }
      } else {
        resolved[first] = this.store.internRow(
          this.rows,
          this.rowOfRef.at(first),
          resolve,
        )
      }
      from = to
    }
    return resolve
  }

  private async internCycle(
    members: readonly number[],
    resolve: (target: number) => number,
  ): Promise<number[]> {
    const inside = new Map(members.map((member, at) => [~member, at]))
    const component = members.map(member =>
      this.rows.rowAt(this.rowOfRef.at(member)),
    )
    const { classes, quotient, text } = await cycleQuotient(
      component,
      inside,
      resolve,
    )
    const nodes = await this.store.internCycle(text, quotient)
    return classes.map(at => nodes[at] ?? -1)
  }
}

// What the cycle reaches is held fixed while its nodes are ranked.
async function cycleQuotient(
  component: readonly Row[],
  inside: ReadonlyMap<number, number>,
  resolve: (target: number) => number,
): Promise<{ classes: number[]; quotient: Row[]; text: string }> {
  const local = (target: number) => {
    const position = inside.get(target)
    return position === undefined ? ~resolve(target) : position
  }
  const edges = new RankableEdges()
  for (const row of component) {
    for (const [at, targets] of row.slots.entries()) {
      const arity = slotsOfRow(row.kind, row.a)[at]?.arity
      edges.list(arity !== 'set', targets.map(local))
    }
    edges.endNode()
  }
  const rank = await rankInOrder({
    size: component.length,
    ...edges.arrays(),
    compareFirst: (x, y) => {
      const left = component[x]
      const right = component[y]
      if (!left || !right) {
        throw new Error('No node to rank')
      }
      return (
        (KIND_INDEX.get(left.kind) ?? 0) - (KIND_INDEX.get(right.kind) ?? 0) ||
        left.a - right.a ||
        left.b - right.b
      )
    },
  })
  const ranks = [...new Set(rank)].sort((x, y) => x - y)
  const classOf = new Map(ranks.map((value, at) => [value, at]))
  const representative = new Map<number, number>()
  for (const [at, value] of rank.entries()) {
    if (!representative.has(value)) {
      representative.set(value, at)
    }
  }
  const quotient = ranks.map(value => {
    const row = component[representative.get(value) ?? 0]
    if (!row) {
      throw new Error('No class representative')
    }
    return {
      ...row,
      slots: row.slots.map((targets, at) =>
        canonicalTargets(
          slotsOfRow(row.kind, row.a)[at]?.arity ?? 'set',
          targets.map(target => {
            const position = inside.get(target)
            return position === undefined
              ? resolve(target)
              : ~(classOf.get(rank[position] ?? 0) ?? 0)
          }),
        ),
      ),
    }
  })
  const text = quotient
    .map(row =>
      [
        KIND_INDEX.get(row.kind) ?? 0,
        row.a,
        row.b,
        ...row.slots.flatMap(targets => [targets.length, ...targets]),
      ].join(','),
    )
    .join(';')
  return {
    classes: component.map((_, at) => classOf.get(rank[at] ?? 0) ?? 0),
    quotient,
    text,
  }
}
