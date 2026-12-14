import type { GraphDeclaredValue } from '../overlay/overlay-type-declarations.js'
import type { JsonValue } from '../util/canonical-json.js'

/** A sort of term a union may hold (RS §1), in the order a union numbers them: word, dependency, group, workspace. */
export type FactUnionMember = 'word' | 'dependency' | 'group' | 'workspace'

/** A union of two or more term sorts `U` (RS §1). */
export type FactUnion<U extends FactUnionMember> = { readonly union: U }

/** A sort of term (§1): a word, a node of a sort the spec declares, a graph, or a union. */
export type FactTermSort = FactUnionMember | 'graph' | FactUnion<FactUnionMember>

/** The sort of a value column of declared type `D`. */
export type FactValue<D> = { readonly value: D }

export type FactSort = FactTermSort | FactValue<unknown>

declare const termSort: unique symbol

/** A term as an answer writes it (§6): its number, of sort `S`. */
export type FactTerm<S extends FactTermSort> = number & { readonly [termSort]?: S }

export type FactCount = number | bigint

/** A union's term (§6): its sort, and the term as that sort is written alone. */
export type FactUnionTerm<U> = U extends FactUnionMember ? { readonly sort: U; readonly term: FactSingle<U> } : never

type Cells<S> = S extends 'workspace'
  ? [graph: FactTerm<'graph'>, workspace: FactTerm<'workspace'>]
  : S extends FactUnion<infer U>
    ? [FactUnionTerm<U>]
    : S extends FactValue<infer D>
    ? [GraphDeclaredValue<D>]
    : S extends FactTermSort
      ? [FactTerm<S>]
      : never

/** A row of columns `C`, flat: a workspace takes two cells, a union's term one (§6). */
export type FactRow<C> = C extends readonly [infer Head, ...infer Rest]
  ? readonly [...Cells<Head>, ...FactRow<Rest>]
  : C extends readonly []
    ? readonly []
    : C extends readonly (infer Column)[]
      ? readonly Cells<Column>[number][]
      : never

/** A term of sort `S` written alone: a workspace as a pair. */
export type FactSingle<S> = S extends 'workspace' ? readonly [FactTerm<'graph'>, FactTerm<'workspace'>] : Cells<S>[0]

/** What names a source of sources `C` (§4.3): the columns of its partition, all but the last, or, alone, its sort. */
export type FactPartition<C> = C extends readonly [infer Only] ? Only : C extends readonly [...infer Partition, unknown] ? Partition : never

/** A source as an answer names it: a row of its partition, or its term alone. */
export type FactSource<P> = P extends readonly unknown[] ? FactRow<P> : FactSingle<P>

type PartitionVariables<P> = P extends readonly unknown[]
  ? { readonly [K in keyof P]: FactVar<Extract<P[K], FactSort>> }
  : readonly [FactVar<Extract<P, FactSort>>]

type Arg = { readonly arg: 'literal'; readonly value: string } | { readonly arg: 'param'; readonly name: string }

type SlotJson = string | { readonly word: Arg; readonly var?: string }

type PatternJson =
  | { readonly fact: string; readonly terms: readonly SlotJson[]; readonly graph?: string }
  | { readonly walk: string; readonly source: SlotJson; readonly node: SlotJson }
  | { readonly closure: string; readonly from: SlotJson; readonly to: SlotJson; readonly depth?: number; readonly reflexive?: true }
  | { readonly rows: FactQueryJson; readonly terms: readonly SlotJson[] }

type PredJson =
  | { readonly pred: 'eq'; readonly value: JsonValue }
  | { readonly pred: 'in'; readonly values: readonly JsonValue[] }
  | { readonly pred: 'cmp'; readonly op: FactOrder; readonly value: number }
  | { readonly pred: 'glob'; readonly match: Arg }
  | { readonly pred: 'field'; readonly name: string; readonly test: PredJson }
  | { readonly pred: 'any'; readonly test: PredJson }
  | { readonly pred: 'and' | 'or'; readonly tests: readonly PredJson[] }
  | { readonly pred: 'not'; readonly test: PredJson }
  | { readonly pred: 'exists' }

/** A query as the engine reads it (docs/query-language.md §2). */
export type FactQueryJson = { readonly op: string } & { readonly [member: string]: unknown }

export type FactOrder = '<' | '<=' | '>' | '>='

/** A column's sort at run time: a term sort, a union's sorts in their order, a graph or a value. */
type Sorted = FactUnionMember | readonly FactUnionMember[] | 'graph' | 'value'

const MEMBERS: readonly FactUnionMember[] = ['word', 'dependency', 'group', 'workspace']

class Cell {
  uses = 0
  readonly born = cells
  constructor(
    public name: string,
    readonly sort: Sorted,
  ) {}
}

let cells = 0

function nextName(): string {
  cells += 1
  return `?${cells}`
}

function cell(sort: Sorted): Cell {
  return new Cell(nextName(), sort)
}

function sortsIn(sort: Sorted): readonly string[] {
  return typeof sort === 'string' ? [sort] : sort
}

function within(sort: Sorted, of: Sorted): boolean {
  const held = sortsIn(of)
  return sortsIn(sort).every((one) => held.includes(one))
}

function sortName(sort: Sorted): string {
  return sortsIn(sort).join(' or ')
}

declare const sorted: unique symbol

let variable: <S>(cell: Cell) => FactVar<S>
let cellOf: (variable: FactVar<unknown>) => Cell

/** A variable of a query, of sort `S`; only a pattern that binds it makes one, for the query it is made in. */
export class FactVar<S> {
  declare readonly [sorted]: S
  readonly #cell: Cell

  private constructor(cell: Cell) {
    this.#cell = cell
  }

  get name(): string {
    return this.#cell.name
  }

  static {
    variable = <S>(cell: Cell) => new FactVar<S>(cell)
    cellOf = (variable) => variable.#cell
  }
}

function used(variable: FactVar<unknown>): string {
  const cell = cellOf(variable)
  cell.uses += 1
  return cell.name
}

let param: <N extends string>(name: N) => FactParam<N>

declare const supplied: unique symbol

/** A param a run supplies (§4.2), as a query root declares it. */
export class FactParam<N extends string> {
  declare readonly [supplied]: N

  private constructor(readonly name: N) {}

  static {
    param = <N extends string>(name: N) => new FactParam(name)
  }
}

function argOf(word: string | FactParam<string>): Arg {
  return typeof word === 'string' ? { arg: 'literal', value: word } : { arg: 'param', name: word.name }
}

declare const needs: unique symbol

/** A test (§4.1) that fits a value whose type meets `N`. */
export type FactTest<N> = { readonly json: PredJson; readonly [needs]?: N }

type Unwrapped<D> = D extends { readonly type: 'ref' | 'shared'; readonly value: infer Inner }
  ? Unwrapped<Inner>
  : D extends { readonly type: 'union'; readonly alternatives: infer Alternatives }
    ? { [K in keyof Alternatives]: Unwrapped<Alternatives[K]> }[keyof Alternatives]
    : D

type Some<B> = true extends B ? true : false

type FieldFits<D, K, N> = D extends { readonly type: 'object'; readonly properties: infer Properties }
  ? K extends keyof Properties
    ? FactFits<Properties[K], N>
    : false
  : D extends { readonly type: 'map'; readonly values: infer Values }
    ? FactFits<Values, N>
    : D extends { readonly type: 'json' }
      ? true
      : false

type Has<D, Kinds> = Some<D extends { readonly type: Kinds | 'json' } ? true : false>

/** Whether a test needing `N` fits some value of declared type `D` (C7). */
export type FactFits<D, N> = N extends { readonly eq: infer V }
  ? [V] extends [GraphDeclaredValue<D>]
    ? true
    : false
  : N extends { readonly glob: true }
    ? Has<Unwrapped<D>, 'string' | 'hex' | 'enum'>
    : N extends { readonly cmp: true }
      ? Has<Unwrapped<D>, 'natural'>
      : N extends { readonly field: infer K; readonly then: infer Then }
        ? Some<FieldFits<Unwrapped<D>, K, Then>>
        : N extends { readonly any: infer Item }
          ? Some<
              Unwrapped<D> extends { readonly type: 'list'; readonly items: infer Items }
                ? FactFits<Items, Item>
                : Unwrapped<D> extends { readonly type: 'json' }
                  ? true
                  : false
            >
          : N extends { readonly all: infer All extends readonly unknown[] }
            ? false extends { [K in keyof All]: FactFits<D, All[K]> }[number]
              ? false
              : true
            : true

/** The declared type a test of a variable of sort `S` reads: a word as a string (C7). */
export type FactTested<S> = S extends 'word' ? { readonly type: 'string' } : S extends FactValue<infer D> ? D : never

export function eq<const V extends JsonValue>(value: V): FactTest<{ readonly eq: V }> {
  return { json: { pred: 'eq', value } }
}

/** `in` (§4.1): the value is one of `values`. */
export function oneOf<const V extends JsonValue>(...values: readonly [V, ...V[]]): FactTest<{ readonly eq: V }> {
  return { json: { pred: 'in', values } }
}

export function cmp(op: FactOrder, value: number): FactTest<{ readonly cmp: true }> {
  return { json: { pred: 'cmp', op, value } }
}

export function glob(match: string | FactParam<string>): FactTest<{ readonly glob: true }> {
  return { json: { pred: 'glob', match: argOf(match) } }
}

export function field<const K extends string, N>(name: K, test: FactTest<N>): FactTest<{ readonly field: K; readonly then: N }> {
  return { json: { pred: 'field', name, test: test.json } }
}

export function any<N>(test: FactTest<N>): FactTest<{ readonly any: N }> {
  return { json: { pred: 'any', test: test.json } }
}

export function and<const N extends readonly [unknown, ...unknown[]]>(
  ...tests: { readonly [K in keyof N]: FactTest<N[K]> }
): FactTest<{ readonly all: N }> {
  return { json: { pred: 'and', tests: tests.map((test) => test.json) } }
}

export function or<const N extends readonly [unknown, ...unknown[]]>(
  ...tests: { readonly [K in keyof N]: FactTest<N[K]> }
): FactTest<{ readonly all: N }> {
  return { json: { pred: 'or', tests: tests.map((test) => test.json) } }
}

export function not<N>(test: FactTest<N>): FactTest<N> {
  return { json: { pred: 'not', test: test.json } }
}

export function exists(): FactTest<{}> {
  return { json: { pred: 'exists' } }
}

type Each<U> = U extends FactUnionMember ? FactVar<U> : never

type Fills<S> = S extends FactUnion<infer U>
  ? FactVar<FactUnion<U>> | Each<U> | ('word' extends U ? string | FactParam<string> : never)
  : FactVar<S>

/** What a slot of a term column of sort `S` takes: a variable of its sorts or fewer, a word where it holds words, or nothing, binding a new one. */
export type FactSlot<S extends FactTermSort> = Fills<S> | undefined

/** The sort of the variable a slot of sort `S` binds, given `A`. */
export type FactBoundSort<S, A> = A extends FactVar<infer T> ? T : A extends string | FactParam<string> ? 'word' : S

/** What a slot of a word column takes: also a word, or a param's words. */
export type FactWordSlot = FactVar<'word'> | string | FactParam<string> | undefined

type JsonKind<T> = T extends string
  ? 'string'
  : T extends number
    ? 'number'
    : T extends boolean
      ? 'boolean'
      : T extends null
        ? 'null'
        : T extends readonly unknown[]
          ? 'list'
          : 'object'

type Overlap<A, B> = A extends unknown
  ? B extends unknown
    ? JsonKind<A> extends JsonKind<B>
      ? [A & B] extends [never]
        ? never
        : true
      : never
    : never
  : never

/** Whether a value of declared type `D` may be one of `E`: values are terms of their content, so of one JSON kind. */
export type FactMeets<D, E> = [Overlap<GraphDeclaredValue<D>, GraphDeclaredValue<E>>] extends [never] ? never : unknown

/** What a slot of a value column of declared type `D` takes. */
export type FactValueSlot<D, E> = (FactVar<FactValue<E>> & FactMeets<D, E>) | undefined

/** Of declarations `R`, the type of predicate `N`'s value column `I`. */
export type FactDeclared<R, N extends keyof R, I extends number> = R[N] extends { readonly values: infer V extends readonly unknown[] }
  ? V[I]
  : R[N] extends { readonly value: infer D }
    ? D
    : never

/** Of declarations `R`, the values predicate `N`'s value column `I` takes. */
export type FactDeclaredValue<R, N extends keyof R, I extends number> = GraphDeclaredValue<FactDeclared<R, N, I>>

type SlotRecord = { readonly kind: 'var'; readonly cell: Cell } | { readonly kind: 'word'; readonly arg: Arg; readonly cell: Cell }

type PatternRecord =
  | { readonly kind: 'fact'; readonly name: string; readonly slots: readonly SlotRecord[]; readonly graph?: Cell }
  | { readonly kind: 'walk'; readonly name: string; readonly slots: readonly SlotRecord[] }
  | {
      readonly kind: 'closure'
      readonly name: string
      readonly slots: readonly SlotRecord[]
      readonly options: FactClosureOptions
    }
  | { readonly kind: 'rows'; readonly rows: FactQueryJson; readonly slots: readonly SlotRecord[] }

export type FactClosureOptions = { readonly depth?: number; readonly reflexive?: true }

function slotJson(slot: SlotRecord): SlotJson {
  switch (slot.kind) {
    case 'var':
      return slot.cell.uses > 0 ? slot.cell.name : '_'
    case 'word':
      return slot.cell.uses > 0 ? { word: slot.arg, var: slot.cell.name } : { word: slot.arg }
  }
}

function pair(terms: readonly SlotJson[], name: string): readonly [SlotJson, SlotJson] {
  const [one, other] = terms
  return terms.length === 2 && one !== undefined && other !== undefined ? [one, other] : fail(`${name} takes two slots, not ${terms.length}`)
}

function patternJson(pattern: PatternRecord): PatternJson {
  const terms = pattern.slots.map(slotJson)
  switch (pattern.kind) {
    case 'fact':
      return pattern.graph !== undefined && pattern.graph.uses > 0
        ? { fact: pattern.name, terms, graph: pattern.graph.name }
        : { fact: pattern.name, terms }
    case 'walk': {
      const [source, node] = pair(terms, pattern.name)
      return { walk: pattern.name, source, node }
    }
    case 'closure': {
      const [from, to] = pair(terms, pattern.name)
      const { depth, reflexive } = pattern.options
      return { closure: pattern.name, from, to, ...(depth === undefined ? {} : { depth }), ...(reflexive === true ? { reflexive } : {}) }
    }
    case 'rows':
      return { rows: pattern.rows, terms }
  }
}

let patternsOf: (scope: FactScope) => readonly PatternJson[]

/** A `match`'s patterns (§4.1); a spec's and a client's predicates are its subclasses' methods. */
export class FactScope {
  readonly #patterns: PatternRecord[] | undefined
  #pending: SlotRecord[] = []

  /** Records its patterns, or, not `recording`, only gives the variables they bind. */
  constructor(recording: boolean) {
    this.#patterns = recording ? [] : undefined
  }

  /** The rows of `rows`, a variable for each column. */
  rows<V extends FactColumns>(rows: FactRows<V>): V {
    const before = cells
    const columns = columnsOf(rows)()
    if (columns.some((column) => cellOf(column).born <= before)) {
      fail('A rows pattern reads rows whose query selects variables of its own')
    }
    for (const column of columns) {
      this.#pend({ kind: 'var', cell: cellOf(column) })
    }
    this.#patterns?.push({ kind: 'rows', rows: rows.json, slots: this.#take() })
    return columns
  }

  protected term<S extends Exclude<FactUnionMember, 'word'>>(sort: S, slot: FactSlot<S>): FactVar<S> {
    return variable<S>(this.#slot(slot, sort))
  }

  /** A slot of the union of `sorts`; `A` is what fills it. */
  protected union<U extends FactUnionMember, A extends FactSlot<FactUnion<U>>>(sorts: readonly U[], slot: A | undefined): FactVar<FactBoundSort<FactUnion<U>, A>> {
    const ordered = MEMBERS.filter((member) => sorts.some((sort) => sort === member))
    return variable<FactBoundSort<FactUnion<U>, A>>(this.#slot(slot, ordered))
  }

  protected word(slot: FactWordSlot): FactVar<'word'> {
    return variable<'word'>(this.#slot(slot, 'word'))
  }

  protected value<D>(slot: FactVar<FactValue<unknown>> | undefined): FactVar<FactValue<D>> {
    return variable<FactValue<D>>(this.#slot(slot, 'value'))
  }

  protected defined<T>(name: string, variables: T): T {
    this.#patterns?.push({ kind: 'fact', name, slots: this.#take() })
    return variables
  }

  protected stated<T extends object>(name: string, variables: T): T & { readonly graph: FactVar<'graph'> } {
    const graph = cell('graph')
    this.#patterns?.push({ kind: 'fact', name, slots: this.#take(), graph })
    return Object.assign(variables, { graph: variable<'graph'>(graph) })
  }

  protected walked<T>(name: string, variables: T): T {
    this.#patterns?.push({ kind: 'walk', name, slots: this.#take() })
    return variables
  }

  protected closed<T>(name: string, variables: T, options: FactClosureOptions): T {
    this.#patterns?.push({ kind: 'closure', name, slots: this.#take(), options })
    return variables
  }

  #slot(slot: FactVar<unknown> | string | FactParam<string> | undefined, sort: Sorted): Cell {
    if (slot === undefined) {
      const fresh = cell(sort)
      this.#pend({ kind: 'var', cell: fresh })
      return fresh
    }
    if (slot instanceof FactVar) {
      const joined = cellOf(slot)
      if (!within(joined.sort, sort)) {
        throw new Error(`A variable of ${sortName(joined.sort)} fills a slot of ${sortName(sort)}`)
      }
      if (this.#patterns !== undefined) {
        used(slot)
      }
      this.#pend({ kind: 'var', cell: joined })
      return joined
    }
    if (!within('word', sort)) {
      throw new Error(`A word fills a slot of ${sortName(sort)}`)
    }
    const word = cell('word')
    this.#pend({ kind: 'word', arg: argOf(slot), cell: word })
    return word
  }

  #pend(slot: SlotRecord): void {
    if (this.#patterns !== undefined) {
      this.#pending.push(slot)
    }
  }

  #take(): readonly SlotRecord[] {
    const taken = this.#pending
    this.#pending = []
    return taken
  }

  static {
    patternsOf = (scope) => (scope.#patterns ?? []).map(patternJson)
  }
}

/** Records a `match`'s tests: `variable`'s value, a word as a string, fits `test`. */
export type FactTester = <S extends 'word' | FactValue<unknown>, N>(
  variable: FactVar<S>,
  test: FactTest<N> & (FactFits<FactTested<S>, N> extends true ? unknown : never),
) => void

declare const shape: unique symbol
declare const bound: unique symbol

export type FactKind = 'rows' | 'paths' | 'answer'

/** Whether a `rows` pattern reads rows: those of a `sources` op have no variables to give, so match the partition instead. */
export type FactBinding = 'bindable' | 'sourcesOpNotReadAsRows'

/** An answer's item as a run gives it, from its JSON (§6); `starts` holds each graph's first workspace's index among all. */
export type FactDecode = (item: unknown, starts: readonly number[]) => unknown

let expression: <K extends FactKind, T, B extends FactBinding>(
  kind: K,
  json: FactQueryJson,
  names: readonly string[],
  sorts: readonly Sorted[],
  fresh: (() => T) | undefined,
  decode?: FactDecode,
) => FactExpr<K, T, B>
let freshOf: <K extends FactKind, T>(expr: FactExpr<K, T, FactBinding>) => (() => T) | undefined
let sortsOf: (expr: FactExpr<FactKind, unknown, FactBinding>) => readonly Sorted[]

/** A query or part of one (§2): rows of the variables `T`, paths, or an answer of items `T`. */
export class FactExpr<K extends FactKind, T, B extends FactBinding = 'bindable'> {
  declare readonly [shape]: T
  declare readonly [bound]: B
  readonly kind: K
  readonly json: FactQueryJson
  /** Its columns' names (§3); for paths, those of its partition. */
  readonly names: readonly string[]
  readonly #sorts: readonly Sorted[]
  readonly #fresh: (() => T) | undefined
  readonly #decode: FactDecode | undefined

  private constructor(
    kind: K,
    json: FactQueryJson,
    names: readonly string[],
    sorts: readonly Sorted[],
    fresh: (() => T) | undefined,
    decode: FactDecode | undefined,
  ) {
    this.kind = kind
    this.json = json
    this.names = names
    this.#sorts = sorts
    this.#fresh = fresh
    this.#decode = decode ?? (kind === 'rows' ? rowDecoder(sorts) : undefined)
  }

  /** How its runs' items are read (§6), if not as JSON gives them. */
  get decode(): FactDecode | undefined {
    return this.#decode
  }

  static {
    expression = <K extends FactKind, T, B extends FactBinding>(
      kind: K,
      json: FactQueryJson,
      names: readonly string[],
      sorts: readonly Sorted[],
      fresh: (() => T) | undefined,
      decode?: FactDecode,
    ) => new FactExpr<K, T, B>(kind, json, names, sorts, fresh, decode)
    freshOf = (expr) => expr.#fresh
    sortsOf = (expr) => expr.#sorts
  }
}

/** Variables of a row's columns, in order. */
export type FactColumns = readonly FactVar<FactSort>[]

/** The sorts of variables `V`, position by position, as a stated fact's tuple and its `graph` is no tuple to map or infer from. */
export type FactSorts<V> = V extends readonly unknown[] ? (number extends V['length'] ? readonly SortOf<V[number]>[] : SortsFrom<V>) : never

type SortsFrom<V extends readonly unknown[], S extends readonly unknown[] = readonly []> = S['length'] extends V['length']
  ? S
  : SortsFrom<V, readonly [...S, SortOf<V[S['length']]>]>

type SortOf<V> = V extends FactVar<infer S> ? S : never

/** Rows of variables `V`'s columns; a `rows` pattern reads them as fresh variables of their sorts. */
export type FactRows<V extends FactColumns, B extends FactBinding = 'bindable'> = FactExpr<'rows', V, B>

/** Paths (§4.3) whose sources are partitioned by columns of sorts `P`, read from sources of sort `F`. */
export type FactPaths<P, F extends FactTermSort> = FactExpr<'paths', { readonly partition: P; readonly from: F }>

export type FactAnswer<I> = FactExpr<'answer', I>

/** Kinds of param a query root declares: one string, or a list of them. */
export type FactParamKinds = { readonly [name: string]: 'one' | 'list' }

export type FactParamValues<P extends FactParamKinds> = {
  readonly [K in keyof P]: P[K] extends 'one' ? string : readonly string[]
}

declare const declared: unique symbol

declare const answering: unique symbol

let rooted: <E, P extends FactParamKinds>(json: FactQueryJson, decode: FactDecode | undefined) => FactParamQuery<E, P>

/** A query, `E` but for its params, whose runs supply params `P`. */
export class FactParamQuery<E, P extends FactParamKinds> {
  declare readonly [declared]: P
  declare readonly [answering]: E
  readonly json: FactQueryJson
  readonly #decode: FactDecode | undefined

  private constructor(json: FactQueryJson, decode: FactDecode | undefined) {
    this.json = json
    this.#decode = decode
  }

  /** How its runs' items are read (§6), if not as JSON gives them. */
  get decode(): FactDecode | undefined {
    return this.#decode
  }

  static {
    rooted = <E, P extends FactParamKinds>(json: FactQueryJson, decode: FactDecode | undefined) => new FactParamQuery<E, P>(json, decode)
  }
}

/** What a run reads: rows or an answer, alone or under declared params. */
export type FactRunnable =
  | FactExpr<'rows' | 'answer', unknown, FactBinding>
  | FactParamQuery<FactExpr<'rows' | 'answer', unknown, FactBinding>, FactParamKinds>

type ItemOfExpr<E> =
  E extends FactExpr<'rows', infer V, FactBinding> ? FactRow<FactSorts<V>> : E extends FactExpr<'answer', infer I, FactBinding> ? I : never

/** The items of a run of `Q`. */
export type FactItem<Q> = Q extends FactParamQuery<infer E, FactParamKinds> ? ItemOfExpr<E> : ItemOfExpr<Q>

/** The params a run of `Q` supplies. */
export type FactParamsOf<Q> = Q extends FactParamQuery<unknown, infer P> ? FactParamValues<P> : undefined

/** A state: its read written in place, flat as a row (§6), then its node. */
export type FactState<F> = readonly [...FactRow<readonly [F]>, node: FactTerm<'dependency'>]

export type FactChain<F> = FactState<F> | readonly [...FactState<F>, next: number]

export type FactPlace<F> = readonly [...FactState<F>, ...next: number[]]

export type FactFlagged = { readonly dependencies?: readonly FactTerm<'dependency'>[]; readonly groups?: readonly FactTerm<'group'>[] }

type BySource<B, P> = B extends true ? { readonly source: FactSource<P> } : {}

export type FactPathCount<P> = { readonly source: FactSource<P>; readonly target: FactTerm<'dependency'>; readonly count: FactCount }

export type FactDepth<P, B> = BySource<B, P> & { readonly target: FactTerm<'dependency'>; readonly depth: number }

export type FactShortest<P, F> = {
  readonly source: FactSource<P>
  readonly target: FactTerm<'dependency'>
  readonly chains: readonly FactChain<F>[]
  readonly paths: readonly number[]
}

export type FactAll<P, F> = {
  readonly source: FactSource<P>
  readonly target: FactTerm<'dependency'>
  readonly count: FactCount
  readonly places: readonly FactPlace<F>[]
  readonly starts: readonly number[]
}

export type FactReach<P> = {
  readonly source: FactSource<P>
  readonly reaches: boolean
  readonly unresolved?: FactFlagged
  readonly incomplete?: FactFlagged
}

export type FactComponent<F> = { readonly reads: readonly FactSingle<F>[]; readonly dependencies: readonly FactTerm<'dependency'>[] }

export type FactBlock<P, F> =
  | {
      readonly read: FactSingle<F>
      readonly dependencies: readonly FactTerm<'dependency'>[]
      readonly edges: readonly (readonly [number, number])[]
    }
  | { readonly source: FactSource<P>; readonly reads: readonly FactSingle<F>[] }

export type FactDominators<P, F, B> = BySource<B, P> & {
  readonly target: FactTerm<'dependency'>
  readonly chains: readonly FactChain<F>[]
  readonly dominators?: number
}

export type FactWhy<P, F, T, B> = BySource<B, P> &
  (T extends true ? { readonly total: FactCount } : {}) & {
    readonly package: FactTerm<'word'>
    readonly chains: readonly FactChain<F>[]
    readonly paths: readonly number[]
  }

export type FactDropped<P, B> = BySource<B, P> & {
  readonly dependencies: readonly FactTerm<'dependency'>[]
  readonly packages: readonly FactTerm<'word'>[]
  readonly unresolved?: FactFlagged
  readonly incomplete?: FactFlagged
}

export type FactVariant<W> = {
  readonly workspace: FactSingle<W>
  readonly package: FactTerm<'word'>
  readonly dependencies: readonly FactTerm<'dependency'>[]
}

export type FactIntroduced<C> = { readonly package: FactTerm<'word'>; readonly uses: readonly FactRow<C>[] }

type Subjects<C, B> = B extends true ? { readonly subjects: readonly FactRow<C>[] } : {}

type Member<D, Name> =
  Unwrapped<D> extends infer U
    ? U extends { readonly type: 'object'; readonly properties: infer Properties }
      ? Name extends keyof Properties
        ? Properties[Name]
        : never
      : U extends { readonly type: 'map'; readonly values: infer Values }
        ? Values
        : U extends { readonly type: 'json' }
          ? U
          : never
    : never

type At<D, Path> = Path extends readonly [infer Name, ...infer Rest] ? At<Member<D, Name>, Rest> : D

/** Whether members `Path` reach a value of some value of declared type `D` (§4.5). */
export type FactReaches<D, Path> = [At<D, Path>] extends [never] ? false : true

/** Whether `by` members `Path` may follow a key of sort `S` (§4.5): only a value's. */
export type FactKeyed<S, Path> = Path extends readonly []
  ? unknown
  : S extends FactValue<infer D>
    ? FactReaches<D, Path> extends true
      ? unknown
      : never
    : never

type Key<S, Path> = S extends 'word' ? FactTerm<'word'> : S extends FactValue<infer D> ? GraphDeclaredValue<At<D, Path>> : never

export type FactKeyCount<S, Path, C, B> =
  | (Subjects<C, B> & { readonly count: number; readonly key: Key<S, Path> })
  | (Subjects<C, B> & { readonly none: number })

export type FactExplanation<F, Attached> = {
  readonly package: FactTerm<'word'>
  readonly states: readonly FactState<F>[]
  readonly edges: readonly (readonly [number, number])[]
  readonly attributions: readonly {
    [Name in keyof Attached & string]: { readonly state: number; readonly name: Name; readonly value: FactSingle<Attached[Name]> }
  }[keyof Attached & string][]
}

type Same<A, B> = A extends FactValue<unknown> ? (B extends FactValue<unknown> ? true : false) : [A] extends [B] ? ([B] extends [A] ? true : false) : false

/** Whether rows of columns `A` and `B` may be set together (C2): the same sorts, any value with any value. */
export type FactSameColumns<A extends readonly unknown[], B extends readonly unknown[]> = A['length'] extends B['length']
  ? false extends { [K in keyof A]: K extends keyof B ? Same<A[K], B[K]> : false }[number]
    ? false
    : true
  : false

type Last<C> = C extends readonly [...unknown[], infer Tail] ? Tail : never

/** What the spec gives the domain operators (§1): its sorts, its walks' source sorts, and the default sources' variables. */
export type FactSpecShape = {
  readonly sorts: Exclude<FactUnionMember, 'word'>
  readonly walks: { readonly [walk: string]: FactTermSort }
  readonly walk: string
  readonly sources: FactColumns
}

type Dependencies = readonly [FactVar<'dependency'>]
type Words = readonly [FactVar<'word'>]
type Workspaces<S extends FactSpecShape> = readonly [S['sources'][0]]
type DefaultFrom<S extends FactSpecShape> = S['walks'][S['walk']]
type FromOf<C, F> = Last<FactSorts<C>> extends F ? unknown : never

/** Rows of some variables, whatever reads them. */
export type FactAnyRows<V extends FactColumns> = FactRows<V, FactBinding>

export type FactWhyOptions<C extends FactColumns, T, B> = {
  readonly packages: FactAnyRows<Words>
  readonly k: number
  readonly sources?: FactAnyRows<C>
  readonly within?: FactAnyRows<Dependencies>
  readonly total: T
  readonly bySource: B
}

export type FactReachOptions = { readonly depth?: number; readonly within?: FactAnyRows<Dependencies> }

export type FactCountByOptions<Path, B> = { readonly by?: Path; readonly subjects?: B }

/** What an `explain` attaches: per name, a body binding a value of the state given it. */
export type FactAttach<Scope, State, A> = { readonly [Name in keyof A]: ($: Scope, state: State) => FactVar<A[Name]> }

type Attached = { readonly [name: string]: FactSort }

/** An `explain`'s packages and sources; what it attaches binds the sources' columns, so takes them given, `domainSources` for the default. */
export type FactExplainOptions<Scope, S extends FactSpecShape, A extends Attached, C extends FactColumns> =
  | {
      readonly packages: FactAnyRows<Words>
      readonly sources?: FactAnyRows<C> & FromOf<C, DefaultFrom<S>>
      readonly attach?: undefined
    }
  | {
      readonly packages: FactAnyRows<Words>
      readonly sources: FactRows<C> & FromOf<C, DefaultFrom<S>>
      readonly attach: FactAttach<Scope, readonly [...C, FactVar<'dependency'>], A>
    }

const ignored: FactTester = () => {}

function columnsOf<V extends FactColumns>(rows: FactAnyRows<V>): () => V {
  return freshOf(rows) ?? fail('A sources op is not read as rows')
}

function fail(message: string): never {
  throw new Error(message)
}

// A row's columns as variables named as the input names them; a variable two columns share keeps the first name.
function named<V extends FactColumns>(columns: V, names: readonly string[]): V {
  const renamed = new Set<Cell>()
  columns.forEach((column, at) => {
    const held = cellOf(column)
    const name = names[at]
    if (name !== undefined && !renamed.has(held)) {
      held.name = name
      renamed.add(held)
    }
  })
  return columns
}

function fresh<S extends FactSort>(sort: Sorted): FactVar<S> {
  return variable<S>(cell(sort))
}

function sortsOfVariables(columns: FactColumns): readonly Sorted[] {
  return columns.map((column) => cellOf(column).sort)
}

// The partition's sorts, or a lone source's, which is the walk's and so no union.
function partitionOf(sorts: readonly Sorted[]): readonly Sorted[] {
  return sorts.length === 1 ? sorts : sorts.slice(0, -1)
}

// The workspace at `index` among all in graph order, as its graph and its number there.
function workspaceAt(index: number, starts: readonly number[]): readonly [number, number] {
  let low = 0
  let high = starts.length - 1
  while (high - low > 1) {
    const middle = (low + high) >>> 1
    if ((starts[middle] ?? fail('No such graph')) <= index) {
      low = middle
    } else {
      high = middle
    }
  }
  return [low, index - (starts[low] ?? 0)]
}

// A union's term `n·k + j` (§6) as its sort `j` and its term `n` in that sort.
function unionTerm(sorts: readonly FactUnionMember[], written: unknown, starts: readonly number[]): unknown {
  if (typeof written !== 'number') {
    return fail(`A union's term ${JSON.stringify(written)} is no number`)
  }
  const sort = sorts[written % sorts.length] ?? fail('No sort of the union')
  const n = Math.floor(written / sorts.length)
  return { sort, term: sort === 'workspace' ? workspaceAt(n, starts) : n }
}

function rowDecoder(sorts: readonly Sorted[]): FactDecode | undefined {
  if (sorts.every((sort) => typeof sort === 'string')) {
    return undefined
  }
  return (row, starts) => {
    if (!Array.isArray(row)) {
      return fail('A row is no list')
    }
    let at = 0
    for (const sort of sorts) {
      if (typeof sort !== 'string') {
        row[at] = unionTerm(sort, row[at], starts)
      }
      at += sort === 'workspace' ? 2 : 1
    }
    return row
  }
}

function singleDecoder(sort: Sorted | undefined): FactDecode | undefined {
  return sort === undefined || typeof sort === 'string' ? undefined : (term, starts) => unionTerm(sort, term, starts)
}

function sourced(input: FactExpr<'paths', unknown, FactBinding>): FactDecode | undefined {
  return fieldsDecoder({ source: rowDecoder(sortsOf(input)) })
}

function attributionsDecoder(values: ReadonlyMap<string, FactDecode>): FactDecode | undefined {
  if (values.size === 0) {
    return undefined
  }
  const attribution: FactDecode = (item, starts) => {
    if (typeof item !== 'object' || item === null) {
      return fail('An attribution is no object')
    }
    const decode = values.get(String(Reflect.get(item, 'name')))
    if (decode !== undefined) {
      Reflect.set(item, 'value', decode(Reflect.get(item, 'value'), starts))
    }
    return item
  }
  return fieldsDecoder({ attributions: eachDecoder(attribution) })
}

function eachDecoder(decode: FactDecode | undefined): FactDecode | undefined {
  return decode === undefined ? undefined : (list, starts) => (Array.isArray(list) ? list.map((item: unknown) => decode(item, starts)) : fail('No list'))
}

function fieldsDecoder(fields: { readonly [field: string]: FactDecode | undefined }): FactDecode | undefined {
  const given = Object.entries(fields).flatMap(([field, decode]) => (decode === undefined ? [] : [[field, decode] as const]))
  if (given.length === 0) {
    return undefined
  }
  return (item, starts) => {
    if (typeof item !== 'object' || item === null) {
      return fail('An item is no object')
    }
    for (const [field, decode] of given) {
      const value: unknown = Reflect.get(item, field)
      if (value !== undefined) {
        Reflect.set(item, field, decode(value, starts))
      }
    }
    return item
  }
}

/** A spec's queries (§2), typed by its sorts, walks and domain, over the patterns of `Scope`. */
export class FactQueries<S extends FactSpecShape, Scope extends FactScope> {
  /** The domain's sources (§1) as rows, which the domain operators read where given no others. */
  readonly domainSources: FactRows<S['sources']>
  readonly #scope: (recording: boolean) => Scope
  readonly #sources: ($: Scope) => S['sources']
  readonly #sourceNames: readonly string[]

  /** Queries whose patterns `scope` makes, the domain's sources' variables those `sources` binds, named `names`. */
  constructor(scope: (recording: boolean) => Scope, sources: ($: Scope) => S['sources'], names: readonly string[]) {
    this.#scope = scope
    this.#sources = sources
    this.#sourceNames = names
    const recording = scope(true)
    const columns = named(sources(recording), names)
    const select = columns.map(used)
    this.domainSources = expression<'rows', S['sources'], 'bindable'>(
      'rows',
      { op: 'match', patterns: patternsOf(recording), select },
      names,
      sortsOfVariables(columns),
      () => sources(scope(false)),
    )
  }

  /** The rows `body`'s patterns and tests give (§4.1), of the variables it returns; `body` only builds patterns, as it runs again for each `rows` pattern of the result. */
  match<const V extends readonly [FactVar<FactSort>, ...FactVar<FactSort>[]]>(body: ($: Scope, test: FactTester) => V): FactRows<V> {
    const scope = this.#scope(true)
    const tests: { var: string; test: PredJson }[] = []
    const columns = body(scope, (variable, test) => {
      tests.push({ var: used(variable), test: test.json })
    })
    const select = columns.map(used)
    const patterns = patternsOf(scope)
    const json = tests.length > 0 ? { op: 'match', patterns, tests, select } : { op: 'match', patterns, select }
    return expression<'rows', V, 'bindable'>('rows', json, select, sortsOfVariables(columns), () => body(this.#scope(false), ignored))
  }

  /** Every term of `sort` the document holds. */
  terms<T extends S['sorts']>(sort: T): FactRows<readonly [FactVar<T>]> {
    return expression<'rows', readonly [FactVar<T>], 'bindable'>('rows', { op: 'terms', sort }, [`?${sort}`], [sort], () => [fresh<T>(sort)] as const)
  }

  graphs(): FactRows<readonly [FactVar<'graph'>]> {
    return expression<'rows', readonly [FactVar<'graph'>], 'bindable'>('rows', { op: 'graphs' }, ['?graph'], ['graph'], () => [fresh<'graph'>('graph')] as const)
  }

  union<A extends FactColumns, B extends FactBinding, C extends FactColumns>(
    left: FactRows<A, B>,
    right: FactAnyRows<C> & (FactSameColumns<FactSorts<A>, FactSorts<C>> extends true ? unknown : never),
  ): FactRows<A, B> {
    return this.#set('union', left, right)
  }

  intersect<A extends FactColumns, B extends FactBinding, C extends FactColumns>(
    left: FactRows<A, B>,
    right: FactAnyRows<C> & (FactSameColumns<FactSorts<A>, FactSorts<C>> extends true ? unknown : never),
  ): FactRows<A, B> {
    return this.#set('intersect', left, right)
  }

  /** `left` without the rows `right` states (§4.1): not stated, not false. */
  except<A extends FactColumns, B extends FactBinding, C extends FactColumns>(
    left: FactRows<A, B>,
    right: FactAnyRows<C> & (FactSameColumns<FactSorts<A>, FactSorts<C>> extends true ? unknown : never),
  ): FactRows<A, B> {
    return this.#set('except', left, right)
  }

  /** `body`, where `ref` stands for `value`, evaluated once (§4.2). */
  let<V extends 'rows' | 'paths', T, B extends FactBinding, K extends FactKind, U, D extends FactBinding>(
    value: FactExpr<V, T, B>,
    body: (ref: FactExpr<V, T, B>) => FactExpr<K, U, D>,
  ): FactExpr<K, U, D> {
    const name = nextName().slice(1)
    const result = body(expression<V, T, B>(value.kind, { op: 'ref', name }, value.names, sortsOf(value), freshOf(value)))
    return expression<K, U, D>(
      result.kind,
      { op: 'let', name, value: value.json, body: result.json },
      result.names,
      sortsOf(result),
      freshOf(result),
      result.decode,
    )
  }

  /** `body`'s query, whose runs supply the params `params` declares. */
  query<const P extends FactParamKinds, E extends FactExpr<'rows' | 'answer', unknown, FactBinding>>(
    params: P,
    body: (param: <N extends keyof P & string>(name: N) => FactParam<N>) => E,
  ): FactParamQuery<E, P> {
    const query = body((name) => param(name))
    return rooted<E, P>(query.json, query.decode)
  }

  paths<W extends keyof S['walks'] & string, C extends FactColumns>(
    walk: W,
    sources: FactAnyRows<C> & FromOf<C, S['walks'][W]>,
    targets: FactAnyRows<Dependencies>,
    within?: FactAnyRows<Dependencies>,
  ): FactPaths<FactPartition<FactSorts<C>>, S['walks'][W]> {
    const json = {
      op: 'paths',
      walk,
      sources: sources.json,
      targets: targets.json,
      ...(within === undefined ? {} : { within: within.json }),
    }
    const names = sources.names.length === 1 ? ['?source'] : sources.names.slice(0, -1)
    return expression<'paths', { readonly partition: FactPartition<FactSorts<C>>; readonly from: S['walks'][W] }, 'bindable'>(
      'paths',
      json,
      names,
      partitionOf(sortsOf(sources)),
      undefined,
    )
  }

  /** The partitions with a path; a `rows` pattern does not read them, so match the partition instead. */
  sources<P, F extends FactTermSort>(
    input: FactPaths<P, F>,
  ): FactRows<PartitionVariables<P>, 'sourcesOpNotReadAsRows'> {
    return expression<'rows', PartitionVariables<P>, 'sourcesOpNotReadAsRows'>(
      'rows',
      { op: 'sources', input: input.json },
      input.names,
      sortsOf(input),
      undefined,
    )
  }

  count<P, F extends FactTermSort>(input: FactPaths<P, F>): FactAnswer<FactPathCount<P>> {
    return this.#answer({ op: 'count', input: input.json }, sourced(input))
  }

  depth<P, F extends FactTermSort, B extends boolean>(
    input: FactPaths<P, F>,
    options: { readonly bySource: B },
  ): FactAnswer<FactDepth<P, B>> {
    return this.#answer({ op: 'depth', input: input.json, bySource: options.bySource }, sourced(input))
  }

  shortest<P, F extends FactTermSort>(input: FactPaths<P, F>, k: number): FactAnswer<FactShortest<P, F>> {
    return this.#answer({ op: 'shortest', input: input.json, k }, sourced(input))
  }

  all<P, F extends FactTermSort>(input: FactPaths<P, F>): FactAnswer<FactAll<P, F>> {
    return this.#answer({ op: 'all', input: input.json }, sourced(input))
  }

  reaches<P, F extends FactTermSort>(input: FactPaths<P, F>): FactAnswer<FactReach<P>> {
    return this.#answer({ op: 'reaches', input: input.json }, sourced(input))
  }

  graph<P, F extends FactTermSort>(input: FactPaths<P, F>): FactAnswer<FactBlock<P, F>> {
    return this.#answer({ op: 'graph', input: input.json }, sourced(input))
  }

  components<P, F extends FactTermSort>(input: FactPaths<P, F>): FactAnswer<FactComponent<F>> {
    return this.#answer({ op: 'components', input: input.json })
  }

  dominators<P, F extends FactTermSort, B extends boolean>(
    input: FactPaths<P, F>,
    options: { readonly bySource: B },
  ): FactAnswer<FactDominators<P, F, B>> {
    return this.#answer({ op: 'dominators', input: input.json, bySource: options.bySource }, sourced(input))
  }

  /** Why each package is present (§5). */
  why<T extends boolean, B extends boolean, C extends FactColumns = S['sources']>(
    options: FactWhyOptions<C, T, B> & FromOf<C, DefaultFrom<S>>,
  ): FactAnswer<FactWhy<FactPartition<FactSorts<C>>, DefaultFrom<S>, T, B>> {
    return this.#answer({
      op: 'why',
      packages: options.packages.json,
      k: options.k,
      total: options.total,
      bySource: options.bySource,
      ...this.#given(options.sources),
      ...(options.within === undefined ? {} : { within: options.within.json }),
    }, this.#sourced(options.sources))
  }

  /** What taking packages out would take with them (§5). */
  dropped<B extends boolean, C extends FactColumns = S['sources']>(
    options: {
      readonly packages: FactAnyRows<Words>
      readonly sources?: FactAnyRows<C>
      readonly bySource: B
    } & FromOf<C, DefaultFrom<S>>,
  ): FactAnswer<FactDropped<FactPartition<FactSorts<C>>, B>> {
    return this.#answer({
      op: 'dropped',
      packages: options.packages.json,
      bySource: options.bySource,
      ...this.#given(options.sources),
    }, this.#sourced(options.sources))
  }

  /** Packages one workspace reads in several ways (§5). */
  variants(workspaces?: FactAnyRows<Workspaces<S>>): FactAnswer<FactVariant<SortOf<S['sources'][0]>>> {
    return this.#answer(workspaces === undefined ? { op: 'variants' } : { op: 'variants', workspaces: workspaces.json })
  }

  /** The direct dependencies that bring packages in, as rows of the default sources' columns and the dependency (§5). */
  introducedBy(packages: FactAnyRows<Words>): FactRows<readonly [...S['sources'], FactVar<'dependency'>]> {
    return expression<'rows', readonly [...S['sources'], FactVar<'dependency'>], 'bindable'>(
      'rows',
      { op: 'introducedBy', packages: packages.json },
      [...this.#sourceNames, '?dependency'],
      [...sortsOf(this.domainSources), 'dependency'],
      () => [...this.#sources(this.#scope(false)), fresh<'dependency'>('dependency')] as const,
    )
  }

  /** `introducedBy`, per package. */
  introducedByPackage(packages: FactAnyRows<Words>): FactAnswer<FactIntroduced<FactSorts<readonly [...S['sources'], FactVar<'dependency'>]>>> {
    const uses = rowDecoder([...sortsOf(this.domainSources), 'dependency'])
    return this.#answer({ op: 'introducedBy', packages: packages.json, byPackage: true }, fieldsDecoder({ uses: eachDecoder(uses) }))
  }

  /** Packages that bring packages in (§5). */
  dependents(packages: FactAnyRows<Words>, options: FactReachOptions = {}): FactRows<Words> {
    return this.#reach('dependents', packages, options)
  }

  /** Packages that packages bring in (§5). */
  dependencies(packages: FactAnyRows<Words>, options: FactReachOptions = {}): FactRows<Words> {
    return this.#reach('dependencies', packages, options)
  }

  /** Per key `body` gives a row of `input`, the rows given it, then those given none (§4.5). */
  countBy<V extends FactColumns, K extends 'word' | FactValue<unknown>, const Path extends readonly string[] = [], B extends boolean = false>(
    input: FactRows<V>,
    body: ($: Scope, row: V) => FactVar<K> & FactKeyed<K, Path>,
    options?: FactCountByOptions<Path, B>,
  ): FactAnswer<FactKeyCount<K, Path, FactSorts<V>, B>> {
    const scope = this.#scope(true)
    const key = used(body(scope, named(columnsOf(input)(), input.names)))
    const subjects = options?.subjects === true
    return this.#answer(
      {
        op: 'countBy',
        input: input.json,
        patterns: patternsOf(scope),
        key,
        ...(options?.by === undefined || options.by.length === 0 ? {} : { by: options.by }),
        ...(subjects ? { subjects: true } : {}),
      },
      subjects ? fieldsDecoder({ subjects: eachDecoder(rowDecoder(sortsOf(input))) }) : undefined,
    )
  }

  /**
   * Why each package is present, as one graph (§5), with what each of `attach` gives at its
   * states: bound to the source's columns, then the state's dependency.
   */
  explain<A extends Attached, C extends FactColumns = S['sources']>(
    options: FactExplainOptions<Scope, S, A, C>,
  ): FactAnswer<FactExplanation<DefaultFrom<S>, A>> {
    const { packages, sources, attach } = options
    const given = this.#given(sources)
    if (attach === undefined) {
      return this.#answer({ op: 'explain', packages: packages.json, attach: [], ...given })
    }
    if (sources === undefined) {
      throw new Error('What an explain attaches binds its sources, domainSources for the default')
    }
    const columns = columnsOf(sources)
    const values = new Map<string, FactDecode>()
    const attached = Object.entries<($: Scope, state: readonly [...C, FactVar<'dependency'>]) => FactVar<FactSort>>(attach).map(([name, body]) => {
      const scope = this.#scope(true)
      const bound = body(scope, named([...columns(), fresh<'dependency'>('dependency')] as const, [...sources.names, '?dependency']))
      const value = used(bound)
      const decode = singleDecoder(cellOf(bound).sort)
      if (decode !== undefined) {
        values.set(name, decode)
      }
      return { name, patterns: patternsOf(scope), value }
    })
    return this.#answer({ op: 'explain', packages: packages.json, attach: attached, ...given }, attributionsDecoder(values))
  }

  #sourced(sources: FactAnyRows<FactColumns> | undefined): FactDecode | undefined {
    return fieldsDecoder({ source: rowDecoder(partitionOf(sortsOf(sources ?? this.domainSources))) })
  }

  #given(sources: FactAnyRows<FactColumns> | undefined): { readonly sources?: FactQueryJson } {
    return sources === undefined || sources === this.domainSources ? {} : { sources: sources.json }
  }

  #set<A extends FactColumns, B extends FactBinding>(operation: string, left: FactRows<A, B>, right: FactAnyRows<FactColumns>): FactRows<A, B> {
    const columns = freshOf(left)
    // A union's rows need not hold the equal columns of its left's.
    const distinct =
      operation === 'union' && columns !== undefined
        ? () => {
            const given = columns()
            return new Set(given.map(cellOf)).size === given.length ? given : fail('A rows pattern reads a union whose left rows repeat a variable')
          }
        : columns
    return expression<'rows', A, B>('rows', { op: 'set', operation, left: left.json, right: right.json }, left.names, sortsOf(left), distinct)
  }

  #reach(op: string, packages: FactAnyRows<Words>, options: FactReachOptions): FactRows<Words> {
    const json = {
      op,
      packages: packages.json,
      ...(options.depth === undefined ? {} : { depth: options.depth }),
      ...(options.within === undefined ? {} : { within: options.within.json }),
    }
    return expression<'rows', Words, 'bindable'>('rows', json, ['?package'], ['word'], () => [fresh<'word'>('word')] as const)
  }

  #answer<I>(json: FactQueryJson, decode?: FactDecode): FactAnswer<I> {
    return expression<'answer', I, 'bindable'>('answer', json, [], [], undefined, decode)
  }
}
