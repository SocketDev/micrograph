import { engine } from '../engine/engine.js'
import { GraphRecordError, engineError } from '../graph/graph-errors.js'
import { isJsonValue } from '../util/canonical-json.js'

import type { NativeFactEngine } from '../query/graph-query-native.js'
import type { MicroSBOMDocument } from './document.js'
import type { MicroSBOMDeclarations } from './builder.js'
import type { FactAnyRows, FactBinding, FactDecode, FactExpr, FactFlagged, FactItem, FactParamsOf, FactRunnable, FactVar } from './query.js'

export type { FactItem, FactParamsOf, FactRunnable } from './query.js'

/** A query that declares no params. */
export type FactUnparamed = FactExpr<'rows' | 'answer', unknown, FactBinding>

/** The host's limits on a query's nesting, nodes and param values (C6). */
export type FactQueryLimits = { readonly maxDepth: number; readonly maxNodes: number; readonly maxParamValues: number }

/** A run's budgets (§8), and the params its query declares. */
export type FactRunOptions<Q> = {
  readonly budget?: number
  readonly timeLimitMs?: number
  readonly memoryLimit?: number
  readonly limits?: FactQueryLimits
} & (FactParamsOf<Q> extends undefined ? { readonly params?: undefined } : { readonly params: FactParamsOf<Q> })

export type FactStreamOptions<Q> = FactRunOptions<Q> & {
  /** A chunk's items' bytes, which one item may exceed. */
  readonly maxChunkBytes?: number
}

export type FactProblem = FactFlagged & { readonly kind: 'unresolved' | 'incomplete' }

export type FactStats = { readonly ms: number; readonly steps: number; readonly held: number; readonly built: number }

export type FactFailure =
  | { readonly kind: 'steps' | 'time' | 'memory'; readonly message: string }
  | { readonly kind: 'query'; readonly rule: 'param' | 'limit'; readonly message: string }

export type FactItems<I> = { readonly chunk: 'items'; readonly value: { readonly sort: string; readonly items: readonly I[] } }

/** How a run ended (§6), with its caveat and stats; items before an error are partial. */
export type FactEnd =
  | { readonly chunk: 'end'; readonly status: 'ok'; readonly problems: readonly FactProblem[]; readonly stats: FactStats }
  | {
      readonly chunk: 'end'
      readonly status: 'error'
      readonly error: FactFailure
      readonly problems: readonly FactProblem[]
      readonly stats: FactStats
    }

export type FactChunk<I> = FactItems<I> | FactEnd

/** A run's value or failure, never both (§6). */
export type FactResult<I> =
  | { readonly status: 'ok'; readonly items: readonly I[]; readonly problems: readonly FactProblem[]; readonly stats: FactStats }
  | Extract<FactEnd, { readonly status: 'error' }>

const FACT_QUERY_RULES = ['spec', 'sort', 'predicate', 'value', 'ref', 'limit', 'param', 'overlay'] as const

export type FactQueryRule = (typeof FACT_QUERY_RULES)[number]

/** A query or engine the engine refuses (§9), naming the rule it breaks. */
export class FactQueryError extends Error {
  constructor(
    readonly rule: FactQueryRule,
    message: string,
  ) {
    super(message)
  }
}

function rethrown(error: unknown): unknown {
  return engineError(
    error,
    (rule, message) => new GraphRecordError(rule, message),
    (kind, rule, message) => {
      const known = FACT_QUERY_RULES.find((name) => name === rule)
      return kind === 'query' && known !== undefined ? new FactQueryError(known, message) : undefined
    },
  )
}

function rethrowing<T>(call: Promise<T>): Promise<T> {
  return call.catch((error: unknown) => {
    throw rethrown(error)
  })
}

function rethrowingNow<T>(call: () => T): T {
  try {
    return call()
  } catch (error) {
    throw rethrown(error)
  }
}

// JSON.parse reads every number as a double, so the engine writes a larger count or total as `{ $bigint }`.
function parsed<I>(text: string, decode: FactDecode | undefined, starts: readonly number[]): FactChunk<I> {
  const chunk: FactChunk<I> = JSON.parse(text)
  if (chunk.chunk === 'items' && decode !== undefined) {
    const items: unknown = chunk.value.items
    if (Array.isArray(items)) {
      items.forEach((item: unknown, at) => {
        items[at] = decode(item, starts)
      })
    }
  }
  if (chunk.chunk === 'items' && text.includes('"$bigint"')) {
    for (const item of chunk.value.items) {
      const held: unknown = item
      if (typeof held !== 'object' || held === null) {
        continue
      }
      for (const field of ['count', 'total']) {
        const big: unknown = Reflect.get(held, field)
        if (typeof big === 'object' && big !== null && '$bigint' in big && typeof big.$bigint === 'string') {
          Reflect.set(held, field, BigInt(big.$bigint))
        }
      }
    }
  }
  return chunk
}

const NUMBERS = new Set(['depth', 'k'])

// JSON has no text for a non-finite number, which the engine reads as String(number).
function number(value: number | undefined): number | string | undefined {
  return value === undefined || Number.isFinite(value) ? value : String(value)
}

type RunOptions = Omit<FactRunOptions<FactRunnable>, 'params'> & { readonly params?: unknown }

function writtenOptions(options: RunOptions): string {
  const { budget, timeLimitMs, memoryLimit, limits, params } = options
  return JSON.stringify({
    params,
    budget: number(budget),
    timeLimitMs: number(timeLimitMs),
    memoryLimit: number(memoryLimit),
    limits: limits && { maxDepth: number(limits.maxDepth), maxNodes: number(limits.maxNodes), maxParamValues: number(limits.maxParamValues) },
  })
}

function written(value: unknown): string {
  return JSON.stringify(value, function (this: unknown, key: string, at: unknown) {
    const pred = typeof this === 'object' && this !== null && 'pred' in this ? this.pred : undefined
    const given: unknown = typeof this === 'object' && this !== null ? Reflect.get(this, key) : at
    if (((pred === 'eq' && key === 'value') || (pred === 'in' && key === 'values')) && !isJsonValue(given)) {
      throw new TypeError(`${pred} takes JSON values`)
    }
    const numeric = NUMBERS.has(key) || (pred === 'cmp' && key === 'value')
    return typeof at === 'number' && !Number.isFinite(at) && numeric ? String(at) : at
  })
}

/** A document's fact queries (docs/query-language.md); runs share it at once. */
export class FactEngine {
  readonly #native: NativeFactEngine
  readonly #starts: readonly number[]

  constructor(native: NativeFactEngine, workspaces: readonly number[]) {
    this.#native = native
    let start = 0
    this.#starts = [0, ...workspaces.map((count) => (start += count))]
  }

  /** The bytes kept cached between runs (§8 B6), which takes effect as a run starts or ends. */
  get cacheLimit(): number {
    return rethrowingNow(() => this.#native.cacheLimit())
  }

  set cacheLimit(bytes: number) {
    rethrowingNow(() => this.#native.setCacheLimit(bytes))
  }

  /** Drops the engine, now or as runs in flight end; every later run and chunk refuses. */
  close(): void {
    this.#native.close()
  }

  /**
   * The answer in chunks (§6), each written as it is read; closing the stream early releases the answer.
   * A chunk size that is no size throws at once; a query the engine refuses throws a `FactQueryError` as the stream is read;
   * a run that fails ends with an error chunk.
   */
  stream<Q extends FactUnparamed>(query: Q, options?: FactStreamOptions<FactUnparamed>): AsyncGenerator<FactChunk<FactItem<Q>>, void, undefined>
  stream<Q extends FactRunnable>(query: Q, ...options: FactStreamArgs<Q>): AsyncGenerator<FactChunk<FactItem<Q>>, void, undefined>
  stream<Q extends FactRunnable>(query: Q, options?: FactStreamOptions<Q> | FactStreamOptions<FactUnparamed>): AsyncGenerator<FactChunk<FactItem<Q>>, void, undefined> {
    const maxChunkBytes = options?.maxChunkBytes
    if (maxChunkBytes !== undefined && !(maxChunkBytes >= 0)) {
      throw new RangeError(`A chunk cannot hold ${maxChunkBytes} bytes`)
    }
    return this.#chunks(query, options ?? {}, maxChunkBytes)
  }

  /** The whole answer; as `stream`, a refused query throws and a failed run is a result. */
  async run<Q extends FactUnparamed>(query: Q, options?: FactRunOptions<FactUnparamed>): Promise<FactResult<FactItem<Q>>>
  async run<Q extends FactRunnable>(query: Q, ...options: FactRunArgs<Q>): Promise<FactResult<FactItem<Q>>>
  async run<Q extends FactRunnable>(query: Q, options?: FactRunOptions<Q> | FactRunOptions<FactUnparamed>): Promise<FactResult<FactItem<Q>>> {
    const items: FactItem<Q>[] = []
    for await (const chunk of this.#chunks<FactItem<Q>>(query, options ?? {}, undefined)) {
      if (chunk.chunk === 'items') {
        for (const item of chunk.value.items) {
          items.push(item)
        }
      } else if (chunk.status === 'ok') {
        return { status: 'ok', items, problems: chunk.problems, stats: chunk.stats }
      } else {
        return chunk
      }
    }
    throw new Error('The run ended without its end')
  }

  async *#chunks<I>(query: FactRunnable, run: RunOptions, maxChunkBytes: number | undefined): AsyncGenerator<FactChunk<I>, void, undefined> {
    const cursor = await rethrowing(this.#native.start(written(query.json), writtenOptions(run)))
    try {
      for (;;) {
        const chunk = parsed<I>(await rethrowing(cursor.next(maxChunkBytes)), query.decode, this.#starts)
        yield chunk
        if (chunk.chunk === 'end') {
          return
        }
      }
    } finally {
      cursor.close()
    }
  }
}

type OptionsFor<Q, O> = FactParamsOf<Q> extends undefined ? [options?: O] : [options: O]

/** A run's options after its query, required where the query declares params: what a helper over runs of any `Q` takes and passes on. */
export type FactRunArgs<Q> = OptionsFor<Q, FactRunOptions<Q>>

export type FactStreamArgs<Q> = OptionsFor<Q, FactStreamOptions<Q>>

/**
 * `document`'s fact query engine, over MicroSBOM's predicates and those `predicates` declares,
 * by default those `document` declares; `marks`, dependencies the host could not resolve, count as unresolved (§7).
 */
export async function factEngine(
  document: MicroSBOMDocument,
  options: { readonly predicates?: MicroSBOMDeclarations; readonly marks?: FactAnyRows<readonly [FactVar<'dependency'>]> } = {},
): Promise<FactEngine> {
  const marks = options.marks === undefined ? undefined : written(options.marks.json)
  const predicates = options.predicates && JSON.stringify(Object.entries(options.predicates))
  return new FactEngine(await rethrowing(engine().factEngineOf(document.native, predicates, marks)), document.native.workspaces())
}
