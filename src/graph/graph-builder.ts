import { arrayUniq, sortedUniq } from '../util/arrays.js'
import {
  canonicalJson,
  compareCodeUnits,
  refuseNonIJsonString,
} from '../util/canonical-json.js'
import {
  classifyGraphRecords,
  graphHeaderBreak,
  graphNodeBreak,
  graphListBreak,
  graphReachedWithinBreaks,
} from '../format/core-rules.js'
import {
  graphFormFailure,
  graphFormOf,
} from './graph-spec.js'
import { graphRecordReader, parseGraphRecord } from './graph-records.js'
import { graphRecordAccess, refuseGraphText } from './graph-validate.js'
import { IdTable, finishHash, hashInt, hashSeed } from '../util/int-list-index.js'
import { IntColumn } from '../util/int-column.js'
import { RankableEdges, rankInOrder } from '../util/refine-in-order.js'
import { forEachStronglyConnected } from '../util/sharing.js'
import { shouldYieldEventLoop, yieldEventLoop } from '../util/yield.js'

import type {
  GraphArity,
  GraphBreak,
  GraphForm,
  GraphKind,
  GraphNumbering,
  GraphNodeAccess,
  GraphPathTrie,
  GraphSlot,
  GraphSpec,
} from './graph-spec.js'
import type { GraphRecord, GraphRecordReader } from './graph-records.js'

// Edges are store nodes or, in a batch, refs it reserved.
export type GraphBuilderInput = { readonly [member: string]: unknown }

/** What a builder needs of one spec, with its typed inputs. */
export type GraphBuilderSpec<Kind extends string, Stored> = {
  readonly spec: GraphSpec
  readonly kinds: readonly Kind[]
  readonly inputOf: (record: GraphRecordReader) => Stored
  readonly refuse: (rule: string, message: string) => Error
}

const ABSENT = -1

type Row = {
  kind: number
  form: number
  strings: number[]
  slots: number[][]
}

type Tables = number[][]

function emptyTables(spec: GraphSpec): Tables {
  return spec.kinds.map(() => [])
}

export function graphKindAt(spec: GraphSpec, kind: number): GraphKind {
  const found = spec.kinds[kind]
  if (!found) {
    throw new Error(`No ${spec.name} kind ${kind}`)
  }
  return found
}

export function graphKindNamed(spec: GraphSpec, name: string): GraphKind {
  const index = spec.kindIndex.get(name)
  if (index === undefined) {
    throw new Error(`No ${spec.name} kind ${name}`)
  }
  return graphKindAt(spec, index)
}

function formAt(spec: GraphSpec, kind: number, form: number): GraphForm {
  const found = spec.kinds[kind]?.forms[form]
  if (!found) {
    throw new Error(`No form ${form} of kind ${kind}`)
  }
  return found
}

export function graphInputForm(
  spec: GraphSpec,
  kind: GraphKind,
  fields: GraphBuilderInput,
): GraphForm {
  const form = graphFormOf(
    kind,
    member => fields[member] !== undefined,
    member => fields[member] === true,
  )
  if (!form) {
    const failure = graphFormFailure(
      kind,
      member => fields[member] !== undefined,
      member => fields[member] === true,
    )
    throw new Error(`${spec.rules.form}: a ${kind.name} ${failure}`)
  }
  return form
}

export function graphInputKind(
  spec: GraphSpec,
  fields: GraphBuilderInput,
): GraphKind {
  const name = fields[spec.inputTypeMember]
  if (typeof name !== 'string') {
    throw new Error(`An input has no ${spec.inputTypeMember}`)
  }
  return graphKindNamed(spec, name)
}

function slotsOfRow(
  spec: GraphSpec,
  kind: number,
  form: number,
): readonly GraphSlot[] {
  return formAt(spec, kind, form).slots
}

class BuilderTables {
  readonly stepIsSet: boolean
  readonly header: string
  readonly fields: (readonly Field[])[][]

  constructor(readonly spec: GraphSpec) {
    const { numbering } = spec
    this.stepIsSet =
      numbering !== undefined &&
      graphKindAt(spec, numbering.kind).arities[numbering.step] === 'set'
    this.header = canonicalJson({
      [spec.typeMember]: spec.headerType,
      spec: spec.name,
      version: spec.version,
    })
    this.fields = fieldTables(spec)
  }

  fieldsOf(kind: number, form: number): readonly Field[] {
    const fields = this.fields[kind]?.[form]
    if (!fields) {
      throw new Error(`No form ${form} of kind ${kind}`)
    }
    return fields
  }

  isReachedWithin(kind: number, form: GraphForm): boolean {
    const within = this.spec.reachedWithin
    return (
      within !== undefined &&
      kind === within.kind &&
      form.index === within.form
    )
  }

}

const BUILDER_TABLES = new WeakMap<GraphSpec, BuilderTables>()

function builderTables(spec: GraphSpec): BuilderTables {
  let found = BUILDER_TABLES.get(spec)
  if (!found) {
    found = new BuilderTables(spec)
    BUILDER_TABLES.set(spec, found)
  }
  return found
}

// The pool holds each edge list as its length, then its targets.
class Rows implements GraphNodeAccess {
  readonly kinds = new IntColumn()
  readonly forms = new IntColumn()
  readonly strings: IntColumn[]
  readonly edgeAt = new IntColumn()
  readonly pool = new IntColumn()
  // The index only finds alike rows, so no output depends on it; a seed per
  // store keeps a document from choosing its rows' slots.
  private readonly seed = hashSeed()

  constructor(readonly spec: GraphSpec) {
    this.strings = Array.from(
      { length: spec.stringColumns },
      () => new IntColumn(),
    )
  }

  get size(): number {
    return this.kinds.length
  }

  kindOf(row: number): number {
    return this.kinds.at(row)
  }

  kindName(row: number): string {
    const kind = this.spec.kinds[this.kinds.at(row)]
    if (!kind) {
      throw new Error(`No node ${row}`)
    }
    return kind.name
  }

  formOf(row: number): GraphForm {
    return formAt(this.spec, this.kinds.at(row), this.forms.at(row))
  }

  stringOf(row: number, column: number): number {
    return this.strings[column]?.at(row) ?? ABSENT
  }

  // The caller pushes the row's edge lists next, in slot order.
  begin(kind: number, form: number, strings: ArrayLike<number>): number {
    this.edgeAt.push(this.pool.length)
    this.forms.push(form)
    for (let column = 0; column < this.strings.length; column++) {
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

  copy(
    rows: Rows,
    row: number,
    strings: ArrayLike<number>,
    to: (target: number) => number,
  ): number {
    const at = this.begin(rows.kindOf(row), rows.forms.at(row), strings)
    rows.forEachList(row, (_, from, end, pool) => {
      this.pool.push(end - from)
      for (let edge = from; edge < end; edge++) {
        this.pool.push(to(pool[edge] ?? 0))
      }
    })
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

  renumberStrings(ids: readonly number[]): void {
    for (const column of this.strings) {
      for (let row = 0; row < column.length; row++) {
        const id = column.at(row)
        if (id === ABSENT) {
          continue
        }
        const to = ids[id]
        if (to === undefined) {
          throw new Error(`No string ${id}`)
        }
        column.set(row, to)
      }
    }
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
      node < 0
        ? formAt(rows.spec, row(node).kind, row(node).form)
        : rows.formOf(node),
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
  spec: GraphSpec,
  row: Pick<Row, 'kind' | 'form' | 'strings'>,
  targetsOf: (slot: number) => ArrayLike<number>,
): string {
  const { kind, form, strings } = row
  const parts = [`${kind},${form},${strings.join(',')}`]
  for (const [at, { targetKind }] of slotsOfRow(spec, kind, form).entries()) {
    parts.push(
      spec.kinds[targetKind]?.cyclic
        ? '*'
        : Array.from(targetsOf(at)).join(','),
    )
  }
  return parts.join('|')
}

function canonicalTargets(
  arity: GraphArity,
  targets: readonly number[],
): number[] {
  return arity === 'set' ? sortedUniq(targets) : arrayUniq(targets)
}

export const CHUNK_SIZE = 1 << 16

export async function* documentChunks(
  records: AsyncIterable<string>,
  size: number,
): AsyncGenerator<string> {
  const chunks = new TextChunks(size)
  let first = true
  yield* chunks.write('[')
  for await (const text of records) {
    yield* chunks.write(`${first ? '' : ','}${text}`)
    first = false
  }
  yield* chunks.write(']')
  yield* chunks.end()
}

export class TextChunks {
  private buffer = ''

  constructor(private readonly size: number) {
    if (!Number.isInteger(size) || size < 2) {
      throw new RangeError(
        `Pieces of ${size} code units: a size is an integer of at least 2, to ` +
          'hold a surrogate pair',
      )
    }
  }

  *write(text: string): Generator<string> {
    const { size } = this
    this.buffer += text
    while (this.buffer.length > size) {
      // A piece never ends inside a surrogate pair, so each encodes alone.
      const high = this.buffer.charCodeAt(size - 1)
      const cut = high >= 0xd800 && high <= 0xdbff ? size - 1 : size
      yield this.buffer.slice(0, cut)
      this.buffer = this.buffer.slice(cut)
    }
  }

  *end(): Generator<string> {
    if (this.buffer) {
      yield this.buffer
    }
  }
}

type StringTable = {
  readonly length: number
  id(text: string): number
  truncate(length: number): void
}

class Strings implements StringTable {
  readonly texts: string[] = []
  private readonly ids = new Map<string, number>()
  private readonly quotes: (string | undefined)[] = []

  get length(): number {
    return this.texts.length
  }

  id(text: string): number {
    let id = this.ids.get(text)
    if (id === undefined) {
      id = this.texts.push(text) - 1
      this.ids.set(text, id)
    }
    return id
  }

  text(id: number): string {
    const text = this.texts[id]
    if (text === undefined) {
      throw new Error(`No string ${id}`)
    }
    return text
  }

  quoted(id: number): string {
    let quoted = this.quotes[id]
    if (quoted === undefined) {
      quoted = JSON.stringify(this.text(id))
      this.quotes[id] = quoted
    }
    return quoted
  }

  truncate(length: number): void {
    for (let id = length; id < this.texts.length; id++) {
      this.ids.delete(this.texts[id] ?? '')
    }
    this.texts.length = length
    this.quotes.length = Math.min(this.quotes.length, length)
  }
}

// A batch's strings, one per use, until its commit interns them.
class PendingStrings implements StringTable {
  readonly texts: string[] = []

  get length(): number {
    return this.texts.length
  }

  id(text: string): number {
    return this.texts.push(text) - 1
  }

  truncate(length: number): void {
    this.texts.length = length
  }
}

/** Only a batch adds cycles, and merges each whole. */
export class GraphBuilder<
  Kind extends string,
  Input,
  Stored extends GraphBuilderInput,
> {
  readonly spec: GraphSpec
  private readonly tables: BuilderTables
  private readonly rows: Rows
  private readonly strings = new Strings()
  private index = new IdTable()
  private readonly cycles = new Map<string, number[]>()
  private readonly cycleOf = new Map<number, readonly number[]>()
  private readonly cycleKeys = new Map<
    readonly number[],
    Map<string, number[]>
  >()
  // Cycles of the nodes `load` added are not in `cycles`.
  private loaded = 0
  // What the store is doing that takes no other writes.
  private writing: string | undefined
  private drops = 0
  private readonly rootSet = new Set<number>()
  private numbered: Promise<GraphBuilderNumbering<Kind>> | undefined
  private readNumbering: GraphBuilderNumbering<Kind> | undefined

  constructor(
    readonly bound: GraphBuilderSpec<Kind, Stored>,
    private readonly toStored: (node: Input) => Stored,
  ) {
    this.spec = bound.spec
    this.tables = builderTables(bound.spec)
    this.rows = new Rows(bound.spec)
  }

  get size(): number {
    return this.rows.size
  }

  /** Counts the refused writes that dropped nodes they had added. */
  get resets(): number {
    return this.drops
  }

  kindOf(node: number): Kind {
    const kind = this.bound.kinds[this.rows.kindOf(node)]
    if (kind === undefined) {
      throw new Error(`No node ${node}`)
    }
    return kind
  }

  /** Whether the node's form sets the identity flag `name`. */
  flag(node: number, name: string): boolean {
    const kind = graphKindAt(this.spec, this.rows.kindOf(node))
    const at = kind.flagNames.indexOf(name)
    return at >= 0 && this.rows.formOf(node).flags[at] === true
  }

  kindIndexOf(node: number): number {
    return this.rows.kindOf(node)
  }

  /** The identity flags the node's form sets, by name. */
  flagsOf(node: number): string[] {
    const { flagNames } = graphKindAt(this.spec, this.rows.kindOf(node))
    const { flags } = this.rows.formOf(node)
    return flagNames.filter((_, at) => flags[at] === true)
  }

  refuse(rule: string, message: string): never {
    throw this.bound.refuse(rule, message)
  }

  private readonly refuser = (rule: string, message: string): never =>
    this.refuse(rule, message)

  private refuseBreak({ rule, detail }: GraphBreak, at = ''): never {
    return this.refuse(rule, `${rule}: ${detail}${at}`)
  }

  /** Refused while a batch commits or a document loads; `serially` queues it. */
  add(node: Input): number {
    return this.addStored(this.stored(node))
  }

  /** @internal */
  stored(node: Input): Stored {
    return this.toStored(node)
  }

  private addStored(node: Stored): number {
    this.writable()
    const size = this.size
    const fields: GraphBuilderInput = node
    const from = String(fields[this.spec.inputTypeMember])
    const strings = this.strings.length
    try {
      this.writeRow(this.rows, node, (kind, target, slot) => {
        this.checkTarget(from, slot, kind, target, size)
        return target
      })
      return this.internLast(size)
    } catch (error) {
      this.rows.truncate(size)
      this.strings.truncate(strings)
      throw error
    }
  }

  batch(): GraphBuilderBatch<Kind, Input, Stored> {
    return new GraphBuilderBatch(this)
  }

  // A commit interns a cycle across an await, so two at once could each add
  // one alike cycle.
  private queue: Promise<unknown> = Promise.resolve()

  /**
   * Runs `run` after the store's queued writes, so its writes are not
   * refused; `run` must not await another write to this store.
   */
  serially<T>(run: () => Promise<T>): Promise<T> {
    const done = this.queue.then(run)
    this.queue = done.catch(() => undefined)
    return done
  }

  /** @internal */
  exclusively<T>(writing: string, write: () => Promise<T>): Promise<T> {
    return this.serially(async () => {
      const rollBack = this.mark()
      this.writing = writing
      try {
        return await write()
      } catch (error) {
        rollBack()
        throw error
      } finally {
        this.writing = undefined
      }
    })
  }

  private mark(): () => void {
    const { size, readNumbering } = this
    const strings = this.strings.length
    const cycles = this.cycles.size
    return () => {
      if (this.size > size) {
        this.drops++
      }
      for (let node = size; node < this.size; node++) {
        this.index.remove(node, this.rows.hash(node))
        this.rootSet.delete(node)
        const cycle = this.cycleOf.get(node)
        if (cycle) {
          this.cycleKeys.delete(cycle)
          this.cycleOf.delete(node)
        }
      }
      for (const text of [...this.cycles.keys()].slice(cycles)) {
        this.cycles.delete(text)
      }
      this.rows.truncate(size)
      this.strings.truncate(strings)
      this.numbered = undefined
      this.readNumbering = readNumbering
    }
  }

  /**
   * Into an empty store, takes a document in the spec's order. The numbering
   * is `doc`'s own positions, skipped records included.
   */
  loadWritten(doc: readonly unknown[]): Promise<GraphBuilderNumbering<Kind>> {
    return this.exclusively('loading a document', () => this.loadInto(doc))
  }

  // A refused load or commit leaves the store as it was, so nothing else
  // writes during one.
  private writable(): void {
    if (this.writing) {
      throw new Error(`A store ${this.writing} takes no other writes`)
    }
  }

  private async loadInto(
    doc: readonly unknown[],
  ): Promise<GraphBuilderNumbering<Kind>> {
    if (this.size) {
      throw new Error('Only an empty store loads a written document')
    }
    await this.checkDocument(doc)
    const { codes, outOfBlock } = classifyGraphRecords(doc, this.spec)
    // Overlay records are the overlays' to check.
    const first = outOfBlock.find(({ at }) => (codes[at] ?? -1) >= 0)
    if (first) {
      const rule = this.spec.rules.blocks
      this.refuse(rule, `${rule}: record ${first.at}, ${first.detail}`)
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
        const rule = this.spec.rules.target
        this.refuse(
          rule,
          `${rule}: record ${at} ${slot.name} names no ${slot.target} ${target}`,
        )
      }
      return nodeOfPosition[target] ?? -1
    }
    const tables = emptyTables(this.spec)
    let reachedWithin = false
    for (at = 0; at < doc.length; at++) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const record = parseGraphRecord(
        this.spec,
        doc[at],
        at,
        true,
        this.refuser,
      )
      if (record === undefined) {
        continue
      }
      const node = this.writeRecord(this.rows, record, nodeOf)
      const hash = this.rows.hash(node)
      const same = this.findNode(node, hash)
      if (same !== undefined) {
        const rule = this.spec.rules.shared
        this.refuse(
          rule,
          `${rule}: record ${at} repeats record ${positions[same]}`,
        )
      }
      this.indexAdd(node, hash)
      tables[record.kind.index]?.push(node)
      reachedWithin ||= this.tables.isReachedWithin(record.kind.index, record.form)
    }
    // Rules read their targets, which forward references load later.
    for (const [node, position] of positions.entries()) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const broken =
        graphNodeBreak(this.spec, this.rows, node, true) ??
        graphListBreak(this.spec, this.rows, node) ??
        graphNodeBreak(this.spec, this.rows, node, false)
      if (broken) {
        this.refuseBreak(broken, ` (record ${position})`)
      }
    }
    if (reachedWithin) {
      await this.checkReachedWithin(
        this.rows,
        positions.length,
        tables,
        node => positions[node],
      )
    }
    const dense = new GraphBuilderNumbering(
      this.bound,
      tables,
      positions.length,
    )
    const gapless = positions.every(
      (position, node) => position === dense.position(node),
    )
    const read = gapless
      ? dense
      : new GraphBuilderNumbering(
          this.bound,
          tables,
          positions.length,
          Int32Array.from(positions),
        )
    this.loaded = positions.length
    this.numbered = Promise.resolve(dense)
    this.readNumbering = read
    return read
  }

  /** Unlike `load`, takes records in any order. */
  async addDocument(doc: readonly unknown[]): Promise<void> {
    await this.checkDocument(doc)
    const { codes } = classifyGraphRecords(doc, this.spec)
    const batch = this.batch()
    const refs = Array.from(codes, code =>
      code >= 0 ? batch.reserve() : undefined,
    )
    const ref = (kind: number, target: number): number => {
      const found = codes[target] === kind ? refs[target] : undefined
      if (found === undefined) {
        const rule = this.spec.rules.target
        this.refuse(
          rule,
          `${rule}: no ${graphKindAt(this.spec, kind).name} ${target}`,
        )
      }
      return found
    }
    const records: (GraphRecord | undefined)[] = []
    const found = emptyTables(this.spec)
    let reachedWithin = false
    for (const [at, entry] of doc.entries()) {
      const record = parseGraphRecord(
        this.spec,
        entry,
        at,
        true,
        this.refuser,
      )
      records.push(record)
      const own = refs[at]
      if (record === undefined || own === undefined) {
        continue
      }
      found[record.kind.index]?.push(at)
      reachedWithin ||= this.tables.isReachedWithin(record.kind.index, record.form)
      batch.defineRecord(own, record, ref)
    }
    const access = graphRecordAccess(records)
    for (const [at, record] of records.entries()) {
      const broken = record
        ? graphNodeBreak(this.spec, access, at, false)
        : undefined
      if (broken) {
        this.refuseBreak(broken, ` (record ${at})`)
      }
    }
    if (reachedWithin) {
      await this.checkReachedWithin(
        access,
        doc.length,
        found,
        position => position,
      )
    }
    await batch.commit()
  }

  private async checkDocument(doc: readonly unknown[]): Promise<void> {
    await refuseGraphText(doc)
    const broken = graphHeaderBreak(this.spec, doc)
    if (broken) {
      this.refuseBreak(broken)
    }
  }

  private async checkReachedWithin(
    nodes: GraphNodeAccess,
    size: number,
    tables: Tables,
    positionOf: (node: number) => number | undefined,
  ): Promise<void> {
    const within = this.spec.reachedWithin
    if (!within) {
      return
    }
    const [broken] = await graphReachedWithinBreaks(
      within,
      nodes,
      size,
      tables[within.kind] ?? [],
      tables[within.scope] ?? [],
      1,
    )
    if (broken) {
      const scope = graphKindAt(this.spec, within.scope)
      const node = graphKindAt(this.spec, within.kind)
      const form = node.forms[within.form]?.name ?? ''
      const listed = scope.defaultForm.slots[within.within]?.name ?? ''
      const from = positionOf(broken.workspace)
      const to = positionOf(broken.member)
      this.refuse(
        within.rule,
        `${within.rule}: ${scope.name} record ${from} reaches a ${form} ` +
          `${node.name} on record ${to}, which is none of its ${listed}`,
      )
    }
  }

  chunks(size = CHUNK_SIZE): AsyncGenerator<string> {
    return documentChunks(this.records(), size)
  }

  async *records(): AsyncGenerator<string> {
    const numbering = await this.numbering()
    yield this.tables.header
    for (const kind of this.spec.blocks) {
      for (const node of numbering.tableOf(kind)) {
        if (shouldYieldEventLoop()) {
          await yieldEventLoop()
        }
        yield this.nodeText(node, numbering)
      }
    }
  }

  /** @internal */
  internStrings(texts: readonly string[]): number[] {
    return texts.map(text => this.strings.id(text))
  }

  private text(id: number): string {
    return this.strings.text(id)
  }

  /** @internal */
  writeRow(
    rows: Rows,
    node: Stored,
    to: (kind: number, target: number, slot: GraphSlot) => number,
    table: StringTable = this.strings,
  ): number {
    const fields: GraphBuilderInput = node
    const kind = graphInputKind(this.spec, fields)
    const form = graphInputForm(this.spec, kind, fields)
    const ids: number[] = []
    for (const { name } of kind.strings) {
      const value = fields[name]
      if (typeof value === 'string') {
        const known = table.length
        ids.push(table.id(value))
        if (table.length > known) {
          refuseNonIJsonString(value)
        }
      } else {
        ids.push(ABSENT)
      }
    }
    const row = rows.begin(kind.index, form.index, ids)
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

  /** @internal */
  writeRecord(
    rows: Rows,
    record: GraphRecord,
    to: (kind: number, target: number, slot: GraphSlot) => number,
    table: StringTable = this.strings,
  ): number {
    const { kind, form, strings, lists } = record
    const ids: number[] = []
    for (const value of strings) {
      ids.push(value === undefined ? ABSENT : table.id(value))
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

  /** @internal */
  internRow(rows: Rows, row: number, to: (target: number) => number): number {
    const node = this.rows.size
    this.rows.copy(rows, row, rows.stringsAt(row), to)
    return this.internLast(node)
  }

  // Drops the last row when an alike node exists.
  private internLast(node: number): number {
    const broken = graphNodeBreak(this.spec, this.rows, node, true)
    if (broken) {
      this.refuseBreak(broken)
    }
    this.canonicalize(node)
    const hash = this.rows.hash(node)
    const found = this.findNode(node, hash)
    if (found !== undefined) {
      this.rows.truncate(node)
      return found
    }
    this.changed()
    this.indexAdd(node, hash)
    return node
  }

  private canonicalize(node: number): void {
    if (!graphListBreak(this.spec, this.rows, node)) {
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

  /** @internal */
  async internCycle(text: string, rows: readonly Row[]): Promise<number[]> {
    if (this.loaded > 0) {
      throw new Error('A loaded store takes no cycles')
    }
    const access = cycleAccess(this.rows, rows)
    for (const at of rows.keys()) {
      const broken = graphNodeBreak(this.spec, access, ~at, true)
      if (broken) {
        this.refuseBreak(broken)
      }
    }
    const known = this.cycles.get(text)
    if (known) {
      return known
    }
    const found = await this.alikeCycle(rows)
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
        slots: slotsOfRow(this.spec, row.kind, row.form).map((slot, at) =>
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
      const key = cycleKey(this.spec, row, at => this.targetsOf(node, at))
      const alike = keys.get(key)
      if (alike) {
        alike.push(node)
      } else {
        keys.set(key, [node])
      }
    }
    this.cycleKeys.set(nodes, keys)
    this.changed()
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
      const key = cycleKey(this.spec, row, at => row.slots[at] ?? [])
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
      const slots = slotsOfRow(this.spec, row.kind, row.form)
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

  private recordAt(node: number): GraphRecord {
    const kind = graphKindAt(this.spec, this.rows.kindOf(node))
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
    const { strings } = graphKindAt(this.spec, this.rows.kindOf(node))
    const column = strings.findIndex(field => field.name === name)
    const id = column < 0 ? ABSENT : this.rows.stringOf(node, column)
    return id === ABSENT ? undefined : this.text(id)
  }

  readStored(node: number): Stored {
    return this.bound.inputOf(graphRecordReader(this.recordAt(node)))
  }

  targetsOf(node: number, slot: number): Int32Array {
    return this.rows.targetsOf(node, slot)
  }

  // `node` itself is not indexed yet.
  private findNode(node: number, hash: number): number | undefined {
    return this.index.find(hash, found => this.rows.same(found, node))
  }

  private indexAdd(node: number, hash: number): void {
    if (this.rows.kindOf(node) === this.spec.roots) {
      this.rootSet.add(node)
    }
    this.index.insert(node, hash)
  }

  numbering(): Promise<GraphBuilderNumbering<Kind>> {
    if (this.writing) {
      return this.settled().then(() => this.numbering())
    }
    this.numbered ??= this.number()
    return this.numbered
  }

  // A write in flight may yet be refused and drop its nodes, so a read that
  // spans awaits waits for it; otherwise it starts at once.
  private async settled(): Promise<void> {
    while (this.writing) {
      await this.queue
    }
  }

  private changed(): void {
    this.numbered = undefined
    this.readNumbering = undefined
  }

  documentNumbering(): Promise<GraphBuilderNumbering<Kind>> {
    if (this.writing) {
      return this.settled().then(() => this.documentNumbering())
    }
    return this.readNumbering
      ? Promise.resolve(this.readNumbering)
      : this.numbering()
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

  async addStore(
    other: GraphBuilder<Kind, never, Stored>,
  ): Promise<(node: number) => number> {
    if (other.spec !== this.spec) {
      throw new Error(
        `A store of ${other.spec.name} adds to no store of ` +
          this.spec.name,
      )
    }
    if (other.writing) {
      await other.settled()
    }
    const { reached, local } = await other.reachable([...other.rootSet])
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
        found = batch.string(other.text(id))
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

  private async number(): Promise<GraphBuilderNumbering<Kind>> {
    const { reached, local } = await this.reachable([...this.rootSet])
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
        for (const field of graphKindAt(this.spec, kind).identity) {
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
    const { numbering } = this.spec
    const tables = emptyTables(this.spec)
    for (const at of byRank) {
      const node = reached[at] ?? 0
      const kind = this.rows.kindOf(node)
      if (kind !== numbering?.kind) {
        tables[kind]?.push(node)
      }
    }
    if (numbering) {
      const rankOf = (node: number) => rank[local[node] ?? 0] ?? 0
      const inRank = (nodes: ArrayLike<number>) =>
        Array.from(nodes).sort((x, y) => rankOf(x) - rankOf(y))
      const children = await this.childrenFirst(numbering, tables, inRank)
      const numbered = new Uint8Array(this.size)
      for (const node of children) {
        numbered[node] = 1
      }
      for (const node of reached) {
        if (this.rows.kindOf(node) === numbering.kind && !numbered[node]) {
          throw new Error(
            `${numbering.rule}: ${this.rows.kindName(node)} ${node} is ` +
              "reached from none of the numbering's roots",
          )
        }
      }
      tables[numbering.kind] = children
    }
    return new GraphBuilderNumbering(this.bound, tables, this.size)
  }

  private async childrenFirst(
    numbering: GraphNumbering,
    tables: Tables,
    inRank: (nodes: ArrayLike<number>) => number[],
  ): Promise<number[]> {
    const roots: number[] = []
    const arities = (node: number) =>
      graphKindAt(this.spec, this.rows.kindOf(node)).arities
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
    for (const root of tables[this.spec.roots] ?? []) {
      visit(root, numbering.roots)
    }
    // Vertex 0 points at the roots; vertex v > 0 is node stepped[v - 1].
    const stepped: number[] = []
    const vertexOf = new Int32Array(this.size).fill(-1)
    const start = new IntColumn()
    const targets = new IntColumn()
    const point = (nodes: readonly number[]) => {
      for (const node of nodes) {
        let vertex = vertexOf[node] ?? -1
        if (vertex < 0) {
          vertex = stepped.push(node)
          vertexOf[node] = vertex
        }
        targets.push(vertex)
      }
      start.push(targets.length)
    }
    start.push(0)
    point(roots)
    for (let at = 0; at < stepped.length; at++) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const targets = this.targetsOf(stepped[at] ?? 0, numbering.step)
      point(this.tables.stepIsSet ? inRank(targets) : Array.from(targets))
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
          .map(member => stepped[member - 1] ?? 0)
        for (const entry of inRank(nodes)) {
          numbered.push(entry)
        }
      },
    )
    return numbered
  }

  private async textRanks(): Promise<Int32Array> {
    const texts = this.strings.texts
    const order = Array.from(texts.keys())
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    order.sort((x, y) => {
      return compareCodeUnits(texts[x] ?? '', texts[y] ?? '')
    })
    const rank = new Int32Array(order.length)
    for (const [at, id] of order.entries()) {
      rank[id] = at
    }
    return rank
  }


  private nodeText(
    node: number,
    numbering: GraphBuilderNumbering<Kind>,
  ): string {
    const kind = this.rows.kindOf(node)
    const form = this.rows.forms.at(node)
    const lists: [number, number][] = []
    this.rows.forEachList(node, (_, from, to) => {
      lists.push([from, to])
    })
    const pool = this.rows.pool.values
    let out = '{'
    for (const field of this.tables.fieldsOf(kind, form)) {
      let value: string | undefined
      if (field.constant !== undefined) {
        value = field.constant
      } else if (field.column !== undefined) {
        const id = this.rows.stringOf(node, field.column)
        value = id === ABSENT ? undefined : this.strings.quoted(id)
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
  arity?: GraphArity
}

// Each form's members in code-unit order, so a node's text is canonical JSON.
function fieldTables(spec: GraphSpec): (readonly Field[])[][] {
  return spec.kinds.map(kind =>
    kind.forms.map(form =>
      [
        {
          name: spec.typeMember,
          quoted: JSON.stringify(spec.typeMember),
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
}

export class GraphBuilderNumbering<Kind extends string> {
  private readonly positions: Int32Array
  readonly end: number

  constructor(
    private readonly bound: GraphBuilderSpec<Kind, unknown>,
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
    for (const kind of bound.spec.blocks) {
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

  table(kind: Kind): readonly number[] {
    return this.tableOf(graphKindNamed(this.bound.spec, kind).index)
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

export class GraphBuilderBatch<
  Kind extends string,
  Input,
  Stored extends GraphBuilderInput,
> {
  private readonly rows: Rows
  // Interned into the store only by a commit, which may be refused.
  private readonly strings = new PendingStrings()
  // -1 until the ref is defined.
  private readonly rowOfRef = new IntColumn()
  private committed = false

  constructor(private readonly store: GraphBuilder<Kind, Input, Stored>) {
    this.rows = new Rows(store.spec)
  }

  reserve(): number {
    this.writable()
    return ~this.rowOfRef.push(-1)
  }

  define(ref: number, node: Input): void {
    this.defineStored(ref, this.store.stored(node))
  }

  /** @internal */
  defineStored(
    ref: number,
    node: Stored,
    to: (kind: number, target: number) => number = (kind, target) => {
      if ((target | 0) !== target) {
        const { spec } = this.store
        throw new Error(
          `${graphInputKind(spec, node).name} names no ` +
            `${graphKindAt(spec, kind).name} ${target}`,
        )
      }
      return target
    },
  ): void {
    this.defineRow(ref, () =>
      this.store.writeRow(this.rows, node, to, this.strings),
    )
  }

  /** @internal */
  defineRecord(
    ref: number,
    record: GraphRecord,
    to: (kind: number, target: number) => number,
  ): void {
    this.defineRow(ref, () =>
      this.store.writeRecord(this.rows, record, to, this.strings),
    )
  }

  /** @internal */
  copyRow(
    ref: number,
    rows: Rows,
    row: number,
    strings: readonly number[],
    to: (target: number) => number,
  ): void {
    this.defineRow(ref, () => this.rows.copy(rows, row, strings, to))
  }

  private defineRow(ref: number, write: () => number): void {
    this.writable()
    const at = ~ref
    if (at < 0 || at >= this.rowOfRef.length || this.rowOfRef.at(at) >= 0) {
      throw new Error(`Ref ${ref} is not reserved or already defined`)
    }
    const size = this.rows.size
    const strings = this.strings.length
    try {
      this.rowOfRef.set(at, write())
    } catch (error) {
      this.rows.truncate(size)
      this.strings.truncate(strings)
      throw error
    }
  }

  /** @internal */
  string(text: string): number {
    return this.strings.id(text)
  }

  add(node: Input): number {
    const ref = this.reserve()
    this.define(ref, node)
    return ref
  }

  /**
   * `within` writes what needs the batch's nodes, such as overlay values, in
   * the same write: when it throws, the commit is refused.
   */
  commit(
    within?: (node: (ref: number) => number) => undefined,
  ): Promise<(ref: number) => number> {
    this.writable()
    this.committed = true
    return this.store.exclusively('committing a batch', async () => {
      const node = await this.commitNow()
      within?.(node)
      return node
    })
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
              `${kind} ${slot.name} names a ` +
                (found === undefined
                  ? 'no node'
                  : graphKindAt(this.store.spec, found).name),
            )
          }
        }
      })
      start[ref + 1] = (start[ref] ?? 0) + inside
    }
    this.rows.renumberStrings(this.store.internStrings(this.strings.texts))
    this.strings.truncate(0)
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
      this.store.spec,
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
  spec: GraphSpec,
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
      const arity = slotsOfRow(spec, row.kind, row.form)[at]?.arity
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
          slotsOfRow(spec, row.kind, row.form)[at]?.arity ?? 'set',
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
