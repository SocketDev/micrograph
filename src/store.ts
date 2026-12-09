import { arrayUniq, sortedUniq } from './arrays.js'
import { canonicalJson, compareCodeUnits } from './canonical-json.js'
import {
  breaksW4,
  classifyGraphRecords,
  richSBOMHeaderBreak,
  richSBOMLoaderBreak,
  richSBOMNodeBreak,
  richSBOMW3bBreaks,
} from './core-rules.js'
import {
  RICH_SBOM_HEADER,
  RICH_SBOM_KINDS,
  RICH_SBOM_SPEC,
  richSBOMSlotsOfForm,
} from './document.js'
import { graphFormFailure, graphFormOf } from './graph-spec.js'
import { parseGraphRecord } from './graph-records.js'
import { IdTable, finishHash, hashInt, hashSeed } from './int-list-index.js'
import { IntColumn } from './int-column.js'
import { RankableEdges, rankInOrder } from './refine-in-order.js'
import { forEachStronglyConnected } from './sharing.js'
import { shouldYieldEventLoop, yieldEventLoop } from './yield.js'

import type { RichSBOMBreak } from './core-rules.js'
import type {
  RichSBOM,
  RichSBOMArity,
  RichSBOMKind,
  RichSBOMSlot,
} from './document.js'
import type {
  GraphForm,
  GraphKind,
  GraphNodeAccess,
  GraphPathTrie,
  GraphSlot,
} from './graph-spec.js'
import type { GraphRecord } from './graph-records.js'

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

const SPEC = RICH_SBOM_SPEC
const COLUMNS = SPEC.stringColumns

const ABSENT = -1

const PRODUCER = SPEC.roots
const NUMBERED = SPEC.numbering.kind
const DEPENDS_ON = SPEC.numbering.step

type Row = {
  kind: number
  form: number
  strings: number[]
  slots: number[][]
}

type Tables = number[][]

function emptyTables(): Tables {
  return SPEC.kinds.map(() => [])
}

function kindAt(kind: number): GraphKind {
  const found = SPEC.kinds[kind]
  if (!found) {
    throw new Error(`No Rich SBOM kind ${kind}`)
  }
  return found
}

function kindNamed(name: string): GraphKind {
  const index = SPEC.kindIndex.get(name)
  if (index === undefined) {
    throw new Error(`No Rich SBOM kind ${name}`)
  }
  return kindAt(index)
}

function formAt(kind: number, form: number): GraphForm {
  const found = SPEC.kinds[kind]?.forms[form]
  if (!found) {
    throw new Error(`No form ${form} of kind ${kind}`)
  }
  return found
}

type Fields = { readonly [name: string]: unknown }

function formOfInput(kind: GraphKind, fields: Fields): GraphForm {
  const form = graphFormOf(
    kind,
    member => fields[member] !== undefined,
    member => fields[member] === true,
  )
  if (!form) {
    throw new Error(
      `W2: a ${kind.name} ${graphFormFailure(kind, member => fields[member] !== undefined)}`,
    )
  }
  return form
}

function slotsOfRow(kind: number, form: number): readonly GraphSlot[] {
  return formAt(kind, form).slots
}

const STEP_IS_SET = kindAt(NUMBERED).arities[DEPENDS_ON] === 'set'

function withinTables(tables: Tables): {
  dependency: readonly number[]
  workspace: readonly number[]
} {
  const { kind, scope } = SPEC.reachedWithin
  return { dependency: tables[kind] ?? [], workspace: tables[scope] ?? [] }
}

function graphRecordAccess(
  records: readonly (GraphRecord | undefined)[],
): GraphNodeAccess {
  const at = (node: number) => {
    const record = records[node]
    if (!record) {
      throw new Error(`No node at ${node}`)
    }
    return record
  }
  return {
    kindOf: node => at(node).kind.index,
    formOf: node => at(node).form,
    targetsOf: (node, slot) => at(node).lists[slot] ?? [],
    stringOf: (node, column) => records[node]?.strings[column],
  }
}

// The pool holds each edge list as its length, then its targets.
class Rows implements GraphNodeAccess {
  readonly kinds = new IntColumn()
  readonly forms = new IntColumn()
  readonly strings = Array.from({ length: COLUMNS }, () => new IntColumn())
  readonly edgeAt = new IntColumn()
  readonly pool = new IntColumn()
  // The index only finds alike rows, so no output depends on it; a seed per
  // store keeps a document from choosing its rows' slots.
  private readonly seed = hashSeed()

  get size(): number {
    return this.kinds.length
  }

  kindOf(row: number): number {
    return this.kinds.at(row)
  }

  kindName(row: number): RichSBOMKind {
    const kind = RICH_SBOM_KINDS[this.kinds.at(row)]
    if (!kind) {
      throw new Error(`No node ${row}`)
    }
    return kind
  }

  formOf(row: number): GraphForm {
    return formAt(this.kinds.at(row), this.forms.at(row))
  }

  stringOf(row: number, column: number): number {
    return this.strings[column]?.at(row) ?? ABSENT
  }

  // The caller pushes the row's edge lists next, in slot order.
  begin(kind: number, form: number, strings: ArrayLike<number>): number {
    this.edgeAt.push(this.pool.length)
    this.forms.push(form)
    for (let column = 0; column < COLUMNS; column++) {
      this.strings[column]?.push(strings[column] ?? ABSENT)
    }
    return this.kinds.push(kind)
  }

  push(row: Row): number {
    const at = this.begin(row.kind, row.form, row.strings)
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
    for (const column of [
      this.kinds,
      this.forms,
      this.edgeAt,
      ...this.strings,
    ]) {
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
    hash = hashInt(hash, this.forms.at(row))
    for (const column of this.strings) {
      hash = hashInt(hash, column.at(row))
    }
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
      this.forms.at(x) !== this.forms.at(y)
    ) {
      return false
    }
    for (const column of this.strings) {
      if (column.at(x) !== column.at(y)) {
        return false
      }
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

  stringsAt(row: number): number[] {
    return this.strings.map(column => column.at(row))
  }

  rowAt(row: number): Row {
    const slots: number[][] = []
    this.forEachList(row, (_, from, to, pool) => {
      slots.push(Array.from(pool.subarray(from, to)))
    })
    return {
      kind: this.kinds.at(row),
      form: this.forms.at(row),
      strings: this.stringsAt(row),
      slots,
    }
  }
}

// A negative target `~at` names `cycle[at]`.
function cycleAccess(rows: Rows, cycle: readonly Row[]): GraphNodeAccess {
  const row = (node: number) => {
    const found = cycle[~node]
    if (!found) {
      throw new Error(`No node ${node} in the cycle`)
    }
    return found
  }
  return {
    kindOf: node => (node < 0 ? row(node).kind : rows.kindOf(node)),
    formOf: node =>
      node < 0 ? formAt(row(node).kind, row(node).form) : rows.formOf(node),
    targetsOf: (node, slot) =>
      node < 0 ? (row(node).slots[slot] ?? []) : rows.targetsOf(node, slot),
    stringOf: (node, column) =>
      node < 0
        ? (row(node).strings[column] ?? ABSENT)
        : rows.stringOf(node, column),
  }
}

// Alike nodes on cycles share exactly identity and edges to acyclic kinds.
function cycleKey(
  row: Pick<Row, 'kind' | 'form' | 'strings'>,
  targetsOf: (slot: number) => ArrayLike<number>,
): string {
  const { kind, form, strings } = row
  const parts = [`${kind},${form},${strings.join(',')}`]
  for (const [at, { targetKind }] of slotsOfRow(kind, form).entries()) {
    parts.push(
      SPEC.kinds[targetKind]?.cyclic
        ? '*'
        : Array.from(targetsOf(at)).join(','),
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

const RECORD_RULES = [
  'E3',
  'E5',
  'W0',
  'W1',
  'W2',
  'W3',
  'W3b',
  'W3c',
  'W3d',
  'W4',
  'W5',
  'W8',
  'W10',
  'W11',
  'W12',
  'W14',
] as const

export type RichSBOMRecordRule = (typeof RECORD_RULES)[number]

export function richSBOMRecordRule(rule: string): RichSBOMRecordRule {
  const known = RECORD_RULES.find(name => name === rule)
  if (known === undefined) {
    throw new Error(`The spec names a rule ${rule} the types do not`)
  }
  return known
}

export class RichSBOMRecordError extends Error {
  constructor(
    readonly rule: RichSBOMRecordRule | RichSBOMBreak['rule'],
    message: string,
  ) {
    super(message)
  }
}

function refuse(rule: string, message: string): never {
  throw new RichSBOMRecordError(richSBOMRecordRule(rule), message)
}

function inputForm(node: RichSBOMNodeInput<unknown>): GraphForm {
  const fields: Fields = node
  return formOfInput(kindNamed(node.kind), fields)
}

function isModuleForm(kind: number, form: GraphForm): boolean {
  const { reachedWithin } = SPEC
  return kind === reachedWithin.kind && form.index === reachedWithin.form
}

export function richSBOMInputSlots(
  node: RichSBOMNodeInput<unknown>,
): readonly RichSBOMSlot[] {
  return richSBOMSlotsOfForm(kindNamed(node.kind).index, inputForm(node).index)
}

export function richSBOMInputAccess(
  nodes: readonly (StoredInput | undefined)[],
): { access: GraphNodeAccess; lists: (readonly number[])[][] } {
  const forms = nodes.map(node => (node ? inputForm(node) : undefined))
  const lists = nodes.map((node, at) => {
    const fields: Fields | undefined = node
    return (forms[at]?.slots ?? []).map(({ name }) => {
      const value = fields?.[name]
      if (typeof value === 'number') {
        return [value]
      }
      const entries: readonly unknown[] = Array.isArray(value) ? value : []
      return entries.filter(entry => typeof entry === 'number')
    })
  })
  const nodeAt = (at: number) => {
    const node = nodes[at]
    if (!node) {
      throw new Error(`No node at ${at}`)
    }
    return node
  }
  const access: GraphNodeAccess = {
    kindOf: at => kindNamed(nodeAt(at).kind).index,
    formOf: at => forms[at] ?? inputForm(nodeAt(at)),
    targetsOf: (at, slot) => lists[at]?.[slot] ?? [],
    stringOf: (at, column) => {
      const node = nodeAt(at)
      const fields: Fields = node
      const field = kindNamed(node.kind).strings[column]
      return field === undefined ? undefined : fields[field.name]
    },
  }
  return { access, lists }
}

async function checkW3b(
  nodes: GraphNodeAccess,
  size: number,
  tables: { dependency: readonly number[]; workspace: readonly number[] },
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
    const rule = SPEC.reachedWithin.rule
    throw new RichSBOMRecordError(
      richSBOMRecordRule(rule),
      `${rule}: workspace record ${positionOf(broken.workspace)} reaches a ` +
        `module dependency on record ${positionOf(broken.member)}, which is ` +
        'none of its members',
    )
  }
}

export function richSBOMRecordOf(
  record: unknown,
  at: number,
  refuseEmptyLists = false,
): GraphRecord | undefined {
  return parseGraphRecord(SPEC, record, at, refuseEmptyLists, refuse)
}

function richSBOMInput(record: GraphRecord): StoredInput {
  const { kind, form, strings, lists } = record
  const list = (slot: number) => [...(lists[slot] ?? [])]
  const one = (slot: number) => lists[slot]?.[0] ?? -1
  const string = (column: number) => strings[column] ?? ''
  switch (kind.name) {
    case 'producer': {
      const source = strings[1]
      return {
        kind: 'producer',
        tool: string(0),
        ...(source === undefined ? {} : { source }),
        workspaces: list(0),
      }
    }
    case 'workspace':
      return {
        kind: 'workspace',
        root: one(0),
        members: list(1),
        unreached: list(2),
      }
    case 'member': {
      const [pkg] = lists[0] ?? []
      return {
        kind: 'member',
        key: string(0),
        ...(pkg === undefined ? {} : { package: pkg }),
        dependencyGroups: list(1),
      }
    }
    case 'dependencyGroup':
      return {
        kind: 'dependencyGroup',
        name: string(0),
        direct: list(0),
        replacements: list(1),
      }
    case 'dependency': {
      if (form.flags[0]) {
        return { kind: 'dependency', package: one(0), unresolved: true }
      }
      const dependsOn = list(1)
      return form.slots[0]?.target === 'member'
        ? { kind: 'dependency', member: one(0), dependsOn }
        : { kind: 'dependency', package: one(0), dependsOn }
    }
    case 'replacement':
      return { kind: 'replacement', from: one(0), to: one(1) }
    case 'package':
      return { kind: 'package', id: string(0) }
    default:
      throw new Error(`No Rich SBOM kind ${kind.name}`)
  }
}

/** Only the members §3 names are read. */
export function richSBOMNodeOf(
  record: unknown,
  at: number,
  refuseEmptyLists = false,
): StoredInput | undefined {
  const read = richSBOMRecordOf(record, at, refuseEmptyLists)
  return read && richSBOMInput(read)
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
    return this.rows.kindName(node)
  }

  /** Whether the node's form sets the identity flag `name`. */
  flag(node: number, name: string): boolean {
    const kind = kindAt(this.rows.kindOf(node))
    const at = kind.flagNames.indexOf(name)
    return at >= 0 && this.rows.formOf(node).flags[at] === true
  }

  kindIndexOf(node: number): number {
    return this.rows.kindOf(node)
  }

  /** The identity flags the node's form sets, by name. */
  flagsOf(node: number): string[] {
    const { flagNames } = kindAt(this.rows.kindOf(node))
    const { flags } = this.rows.formOf(node)
    return flagNames.filter((_, at) => flags[at] === true)
  }

  isUnresolved(node: number): boolean {
    return this.flag(node, 'unresolved')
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

  private async addWritten(
    doc: readonly unknown[],
  ): Promise<RichSBOMNumbering> {
    checkHeader(doc)
    const { codes, outOfBlock } = classifyGraphRecords(doc)
    // Overlay records are the overlays' to check.
    const first = outOfBlock.find(({ at }) => (codes[at] ?? -1) >= 0)
    if (first) {
      const rule = SPEC.rules.blocks
      refuse(rule, `${rule}: record ${first.at}, ${first.detail}`)
    }
    const nodeOfPosition = new Int32Array(doc.length).fill(-1)
    const positions: number[] = []
    for (const [at, code] of codes.entries()) {
      if (code >= 0) {
        nodeOfPosition[at] = positions.push(at) - 1
      }
    }
    let at = 0
    const nodeOf = (kind: number, target: number, slot: GraphSlot) => {
      if (codes[target] !== kind) {
        const rule = SPEC.rules.target
        refuse(
          rule,
          `${rule}: record ${at} ${slot.name} names no ${slot.target} ${target}`,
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
      const record = richSBOMRecordOf(doc[at], at, true)
      if (record === undefined) {
        continue
      }
      const node = this.writeRecord(this.rows, record, nodeOf)
      const broken =
        richSBOMNodeBreak(this.rows, node) ??
        breaksW4(this.rows, node) ??
        richSBOMLoaderBreak(this.rows, node)
      if (broken) {
        throw new RichSBOMRecordError(
          broken.rule,
          `${broken.rule}: ${broken.detail} (record ${at})`,
        )
      }
      const hash = this.rows.hash(node)
      const same = this.findNode(node, hash)
      if (same !== undefined) {
        const rule = SPEC.rules.shared
        refuse(rule, `${rule}: record ${at} repeats record ${positions[same]}`)
      }
      this.indexAdd(node, hash)
      tables[record.kind.index]?.push(node)
      modules ||= isModuleForm(record.kind.index, record.form)
    }
    if (modules) {
      await checkW3b(
        this.rows,
        positions.length,
        withinTables(tables),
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
    const { codes } = classifyGraphRecords(doc)
    const batch = this.batch()
    const refs = Array.from(codes, code =>
      code >= 0 ? batch.reserve() : undefined,
    )
    const ref = (kind: number, target: number): number => {
      const found = codes[target] === kind ? refs[target] : undefined
      if (found === undefined) {
        const rule = SPEC.rules.target
        refuse(rule, `${rule}: no ${kindAt(kind).name} ${target}`)
      }
      return found
    }
    const records: (GraphRecord | undefined)[] = []
    const found = emptyTables()
    let modules = false
    for (const [at, entry] of doc.entries()) {
      const record = richSBOMRecordOf(entry, at, true)
      records.push(record)
      const own = refs[at]
      if (record === undefined || own === undefined) {
        continue
      }
      found[record.kind.index]?.push(at)
      modules ||= isModuleForm(record.kind.index, record.form)
      batch.defineRecord(own, record, ref)
    }
    const access = graphRecordAccess(records)
    for (const [at, record] of records.entries()) {
      const broken = record ? richSBOMLoaderBreak(access, at) : undefined
      if (broken) {
        throw new RichSBOMRecordError(
          broken.rule,
          `${broken.rule}: ${broken.detail} (record ${at})`,
        )
      }
    }
    if (modules) {
      await checkW3b(
        access,
        doc.length,
        withinTables(found),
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
    for (const kind of SPEC.blocks) {
      for (const node of numbering.tableOf(kind)) {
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
    to: (kind: number, target: number, slot: GraphSlot) => number,
  ): number {
    const fields: Fields = node
    const kind = kindNamed(node.kind)
    const form = formOfInput(kind, fields)
    const strings: number[] = []
    for (const { name } of kind.strings) {
      const value = fields[name]
      strings.push(typeof value === 'string' ? this.string(value) : ABSENT)
    }
    const row = rows.begin(kind.index, form.index, strings)
    const { pool } = rows
    for (const slot of form.slots) {
      const value = fields[slot.name]
      const targets: readonly unknown[] = Array.isArray(value)
        ? value
        : value === undefined
          ? []
          : [value]
      if (slot.arity === 'one' && targets.length !== 1) {
        throw new Error(`${kind.name} has no ${slot.name}`)
      }
      pool.push(targets.length)
      for (const target of targets) {
        if (typeof target !== 'number') {
          throw new Error(
            `${kind.name} ${slot.name} names no node ${String(target)}`,
          )
        }
        pool.push(to(slot.targetKind, target, slot))
      }
    }
    return row
  }

  writeRecord(
    rows: Rows,
    record: GraphRecord,
    to: (kind: number, target: number, slot: GraphSlot) => number,
  ): number {
    const { kind, form, strings, lists } = record
    const ids: number[] = []
    for (const value of strings) {
      ids.push(value === undefined ? ABSENT : this.string(value))
    }
    const row = rows.begin(kind.index, form.index, ids)
    const { pool } = rows
    for (const [at, slot] of form.slots.entries()) {
      const targets = lists[at] ?? []
      pool.push(targets.length)
      for (const target of targets) {
        pool.push(to(slot.targetKind, target, slot))
      }
    }
    return row
  }

  /** @internal */
  checkTarget(
    from: string,
    slot: GraphSlot,
    expected: number,
    target: number,
    size = this.size,
  ): void {
    if (!Number.isInteger(target) || target < 0 || target >= size) {
      throw new Error(`${from} ${slot.name} names no node ${target}`)
    }
    if (this.rows.kindOf(target) !== expected) {
      throw new Error(`${from} ${slot.name} names a ${this.kindOf(target)}`)
    }
  }

  internRow(rows: Rows, row: number, to: (target: number) => number): number {
    const node = this.rows.begin(
      rows.kindOf(row),
      rows.forms.at(row),
      rows.stringsAt(row),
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
      .formOf(node)
      .slots.map((slot, at) =>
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
        slots: slotsOfRow(row.kind, row.form).map((slot, at) =>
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
      const slots = slotsOfRow(row.kind, row.form)
      for (const [at, targets] of row.slots.entries()) {
        edges.list(slots[at]?.arity !== 'set', targets.map(value))
      }
      edges.endNode()
      identity.push([row.kind, row.form, ...row.strings])
    }
    for (const node of stored) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const slots = this.rows.formOf(node).slots
      this.rows.forEachList(node, (slot, from, to, pool) => {
        edges.list(
          slots[slot]?.arity !== 'set',
          Array.from(pool.subarray(from, to), value),
        )
      })
      edges.endNode()
      identity.push([
        this.rows.kinds.at(node),
        this.rows.forms.at(node),
        ...this.rows.stringsAt(node),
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
    const read = richSBOMInput(this.recordAt(node))
    return read.kind === 'package'
      ? { kind: 'package', id: parse(read.id) }
      : read
  }

  private recordAt(node: number): GraphRecord {
    const kind = kindAt(this.rows.kindOf(node))
    const form = this.rows.formOf(node)
    return {
      kind,
      form,
      strings: kind.strings.map((_, column) => {
        const id = this.rows.stringOf(node, column)
        return id === ABSENT ? undefined : this.text(id)
      }),
      lists: form.slots.map((_, slot) =>
        Array.from(this.targetsOf(node, slot)),
      ),
    }
  }

  identity(node: number, name: string): string | undefined {
    const column = kindAt(this.rows.kindOf(node)).strings.findIndex(
      field => field.name === name,
    )
    const id = column < 0 ? ABSENT : this.rows.stringOf(node, column)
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
    if (this.rows.kindOf(node) === PRODUCER) {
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
      batch.copyRow(
        ref(node),
        other.rows,
        node,
        other.rows.stringsAt(node).map(string),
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
      const slots = this.rows.formOf(node).slots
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
        const kind = this.rows.kindOf(left)
        const kinds = kind - this.rows.kindOf(right)
        if (kinds) {
          return kinds
        }
        const leftForm = this.rows.formOf(left)
        const rightForm = this.rows.formOf(right)
        for (const field of kindAt(kind).identity) {
          const order =
            'flag' in field
              ? Number(leftForm.flags[field.flag] === true) -
                Number(rightForm.flags[field.flag] === true)
              : compareText(
                  this.rows.stringOf(left, field.string),
                  this.rows.stringOf(right, field.string),
                )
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
      const kind = this.rows.kindOf(node)
      if (kind !== NUMBERED) {
        tables[kind]?.push(node)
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
      if (this.rows.kindOf(node) === NUMBERED && !numbered[node]) {
        throw new Error(
          `W3b, W13: dependency ${node} is reached through no workspace's groups or unreached`,
        )
      }
    }
    tables[NUMBERED] = dependencies
    return new RichSBOMNumbering(tables, this.size)
  }

  private async childrenFirst(
    tables: Tables,
    inRank: (nodes: ArrayLike<number>) => number[],
  ): Promise<number[]> {
    const roots: number[] = []
    const arities = (node: number) => kindAt(this.rows.kindOf(node)).arities
    const visit = (node: number, tries: readonly GraphPathTrie[]) => {
      for (const { slot, leaf, below } of tries) {
        const listed = this.targetsOf(node, slot)
        const targets = arities(node)[slot] === 'set' ? inRank(listed) : listed
        for (const target of targets) {
          if (leaf) {
            roots.push(target)
          }
          if (below.length) {
            visit(target, below)
          }
        }
      }
    }
    for (const producer of tables[PRODUCER] ?? []) {
      visit(producer, SPEC.numbering.roots)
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
      const targets = this.targetsOf(dependencies[at] ?? 0, DEPENDS_ON)
      point(STEP_IS_SET ? inRank(targets) : Array.from(targets))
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
    const kind = this.rows.kindOf(node)
    const form = this.rows.forms.at(node)
    const lists: [number, number][] = []
    this.rows.forEachList(node, (_, from, to) => {
      lists.push([from, to])
    })
    const pool = this.rows.pool.values
    let out = '{'
    for (const field of fieldsOf(kind, form)) {
      let value: string | undefined
      if (field.constant !== undefined) {
        value = field.constant
      } else if (field.column !== undefined) {
        const id = this.rows.stringOf(node, field.column)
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

const FIELDS: (readonly Field[])[][] = SPEC.kinds.map(kind =>
  kind.forms.map(form =>
    [
      {
        name: SPEC.typeMember,
        quoted: JSON.stringify(SPEC.typeMember),
        constant: JSON.stringify(kind.name),
      },
      ...kind.flagNames.flatMap((name, at) =>
        form.flags[at]
          ? [{ name, quoted: JSON.stringify(name), constant: 'true' }]
          : [],
      ),
      ...kind.strings.map(({ name }, column) => ({
        name,
        quoted: JSON.stringify(name),
        column,
      })),
      ...form.slots.map(({ name, arity }, slot) => ({
        name,
        quoted: JSON.stringify(name),
        slot,
        arity,
      })),
    ].sort(({ name: x }, { name: y }) => compareCodeUnits(x, y)),
  ),
)

// A node's members in code-unit order, so its text is canonical JSON.
function fieldsOf(kind: number, form: number): readonly Field[] {
  const fields = FIELDS[kind]?.[form]
  if (!fields) {
    throw new Error(`No form ${form} of kind ${kind}`)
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
    for (const kind of SPEC.blocks) {
      const nodes = this.tableOf(kind)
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
    return this.tableOf(kindNamed(kind).index)
  }

  tableOf(kind: number): readonly number[] {
    return this.tables[kind] ?? []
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
    to: (kind: number, target: number) => number = (kind, target) => {
      if ((target | 0) !== target) {
        throw new Error(`${node.kind} names no ${kindAt(kind).name} ${target}`)
      }
      return target
    },
  ): void {
    this.defineRow(ref, () => this.store.writeRow(this.rows, node, to))
  }

  /** @internal */
  defineRecord(
    ref: number,
    record: GraphRecord,
    to: (kind: number, target: number) => number,
  ): void {
    this.defineRow(ref, () => this.store.writeRecord(this.rows, record, to))
  }

  /** @internal */
  copyRow(
    ref: number,
    rows: Rows,
    row: number,
    strings: readonly number[],
    to: (target: number) => number,
  ): void {
    this.defineRow(ref, () => {
      const copy = this.rows.begin(
        rows.kindOf(row),
        rows.forms.at(row),
        strings,
      )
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
      const kind = this.rows.kindName(row)
      const slots = this.rows.formOf(row).slots
      let inside = 0
      this.rows.forEachList(row, (at, from, to, pool) => {
        const slot = slots[at]
        if (!slot) {
          throw new Error(`${kind} has no slot ${at}`)
        }
        for (let index = from; index < to; index++) {
          const target = pool[index] ?? 0
          if (target >= 0) {
            this.store.checkTarget(kind, slot, slot.targetKind, target)
            continue
          }
          inside++
          const named = ~target < refs ? this.rowOfRef.at(~target) : -1
          const found = named < 0 ? undefined : this.rows.kindOf(named)
          if (found !== slot.targetKind) {
            throw new Error(
              `${kind} ${slot.name} names a ${found === undefined ? 'no node' : kindAt(found).name}`,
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
      const arity = slotsOfRow(row.kind, row.form)[at]?.arity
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
      if (left.kind !== right.kind || left.form !== right.form) {
        return left.kind - right.kind || left.form - right.form
      }
      for (let column = 0; column < left.strings.length; column++) {
        const order = (left.strings[column] ?? 0) - (right.strings[column] ?? 0)
        if (order) {
          return order
        }
      }
      return 0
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
          slotsOfRow(row.kind, row.form)[at]?.arity ?? 'set',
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
        row.kind,
        row.form,
        ...row.strings,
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
