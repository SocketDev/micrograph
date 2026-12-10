import { createRequire } from 'node:module'
import { resolve } from 'node:path'

import { GraphRecordError } from '../graph/graph-validate.js'
import { GRAPH_QUERY_LIMITS, GraphQueryError, GraphQueryPlan } from './graph-query.js'

import type { GraphPathTrie, GraphSpec, GraphSubjectLevel } from '../graph/graph-spec.js'
import type { GraphQueryBudget } from './graph-query-model.js'
import type { GraphOverlayView } from './graph-query-overlays.js'
import type { GraphPrefixMode } from './graph-query-subjects.js'
import type {
  GraphQueryLimits,
  GraphQueryNode,
  GraphQueryParams,
  GraphQuerySort,
  GraphRunOptions,
  QueryExpr,
} from './graph-query.js'

export const GRAPH_QUERY_NATIVE_VERSION = '0.2.0'

type NativeCompiled = { readonly sort: string; readonly params: string[] }

type NativeEngineHandle = {
  overlayKinds(kinds: Record<string, string>): void
  overlayRevision(revision: number): void
  overlayValues(name: string, starts: Uint32Array, paths: Int32Array, texts: string[]): void
  compile(node: string, limits: string | null): NativeCompiled
  run(node: string, params: string[], options: string): Promise<string>
}

export type GraphQueryNative = {
  version(): string
  NativeEngine: new (
    spec: string,
    document: Uint8Array,
    hasOverlays: boolean,
    unresolvedOverlays: string[],
  ) => NativeEngineHandle
}

function isGraphQueryNative(value: unknown): value is GraphQueryNative {
  return (
    typeof value === 'object' &&
    value !== null &&
    'version' in value &&
    typeof value.version === 'function' &&
    'NativeEngine' in value &&
    typeof value.NativeEngine === 'function'
  )
}

/** Loads a native build, refusing one of another version. */
export function loadGraphQueryNative(path: string): GraphQueryNative {
  const loaded: unknown = createRequire(import.meta.url)(resolve(path))
  if (!isGraphQueryNative(loaded)) {
    throw new Error(`${path} is no rich-sbom native build`)
  }
  const version = loaded.version()
  if (version !== GRAPH_QUERY_NATIVE_VERSION) {
    throw new Error(`${path} is native ${version}, not ${GRAPH_QUERY_NATIVE_VERSION}`)
  }
  return loaded
}

function trie({ slot, leaf, below }: GraphPathTrie): unknown {
  return { slot, leaf, below: below.map(trie) }
}

function level(at: GraphSubjectLevel): unknown {
  switch (at.type) {
    case 'walk':
      return { type: 'walk', walk: at.walk.name, kind: at.kind }
    case 'union':
      return {
        type: 'union',
        kind: at.kind,
        parts: at.parts.map(part =>
          'each' in part ? { each: part.each, walk: part.walk.name } : { level: part.level, walk: part.walk.name },
        ),
      }
    case 'reach':
      return { ...at, roots: at.roots.map(trie), collect: at.collect.map(trie) }
    default:
      return at
  }
}

/** The parts of a compiled spec the native engine reads. */
export function nativeSpec(spec: GraphSpec): string {
  return JSON.stringify({
    typeMember: spec.typeMember,
    rules: { record: spec.rules.record, form: spec.rules.form, member: spec.rules.member },
    kinds: spec.kinds.map(kind => ({
      index: kind.index,
      name: kind.name,
      strings: kind.strings.map(({ name, optional }) => ({ name, optional })),
      flagNames: kind.flagNames,
      roles: kind.roles,
      forms: kind.forms.map(form => ({
        index: form.index,
        name: form.name,
        slots: form.slots.map(({ role, name, arity, targetKind }) => ({ role, name, arity, targetKind })),
        flags: form.flags,
        parse: form.parse,
        required: form.required,
        allowed: [...form.allowed],
      })),
      defaultForm: kind.defaultForm.index,
      discriminators: kind.discriminators,
    })),
    walks: [...spec.walks.values()].map(walk => ({
      name: walk.name,
      from: walk.from,
      roots: walk.roots,
      step: walk.step,
      node: walk.node,
      rewrite: walk.rewrite ?? null,
      cross: walk.cross ?? null,
      unresolved: walk.unresolved ?? null,
    })),
    subjects: [...spec.subjects.values()].map(subject => ({
      name: subject.name,
      levels: subject.levels.map(level),
      kinds: subject.kinds,
      keys: subject.keys,
    })),
  })
}

export type NativeCell = readonly [a: number, b: number, mode: GraphPrefixMode, list: readonly number[]]

/** Subjects of one kind as cells; `complemented`, every subject of the kind but those. */
export type NativeSubjectSet = {
  readonly kind: string
  readonly complemented: boolean
  readonly cells: readonly NativeCell[]
}

export type NativeSegment = { readonly into: number; readonly source: number; readonly nodes: readonly number[] }

export type NativeQueryValue =
  | {
      readonly sort: 'nodes'
      readonly nodes: readonly number[]
      readonly complemented?: true
      readonly universe?: { readonly key: string; readonly kind: number }
      readonly within?: string
    }
  | { readonly sort: 'subjects'; readonly set: NativeSubjectSet }
  | {
      readonly sort: 'occurrences'
      readonly occurrences: {
        readonly kind: string
        readonly targets: readonly number[]
        readonly reached: NativeSubjectSet
        readonly crossed: NativeSubjectSet
        readonly into: readonly number[]
      }
    }
  | {
      readonly sort: 'rewrites'
      readonly rewrites: readonly {
        readonly pair: number
        readonly from: number
        readonly to: number
        readonly sources: readonly number[]
      }[]
    }
  | {
      readonly sort: 'subgraphs'
      readonly subgraphs: readonly {
        readonly source: number
        readonly roots: readonly number[]
        readonly nodes: readonly number[]
        readonly targets: readonly number[]
        readonly edges: readonly (readonly [node: number, targets: readonly number[]])[]
      }[]
    }
  | { readonly sort: 'paths'; readonly paths: readonly { readonly source: number; readonly path: readonly number[] }[] }
  | { readonly sort: 'counts'; readonly counts: readonly { readonly source: number; readonly count: number | bigint }[] }
  | {
      readonly sort: 'intos'
      readonly intos: readonly { readonly into: number; readonly reaches: boolean; readonly unresolved: readonly number[] }[]
    }
  | {
      readonly sort: 'chains'
      readonly chains: readonly {
        readonly target: number
        readonly into?: number
        readonly paths: readonly (readonly NativeSegment[])[]
        readonly total?: bigint
      }[]
    }

export type NativeQueryResult = (
  | { readonly ok: true; readonly value: NativeQueryValue }
  | {
      readonly ok: false
      readonly error: { readonly kind: GraphQueryBudget | 'unanswerable' | 'query'; readonly message: string }
    }
) & {
  readonly problems: readonly { readonly kind: 'unresolved'; readonly nodes: readonly number[] }[]
  readonly stats: { readonly ms: number; readonly steps: number; readonly held: number }
}

export type GraphQueryNativeHost = {
  readonly overlays?: GraphOverlayView
  readonly unresolvedOverlays?: readonly string[]
}

// The native side writes `<kind>:<rule>` on the first line of what it throws.
function rethrown(error: unknown): unknown {
  if (!(error instanceof Error)) {
    return error
  }
  const split = error.message.indexOf('\n')
  const [kind, rule] = error.message.slice(0, split).split(':')
  const message = error.message.slice(split + 1)
  if (kind === 'query' && rule !== undefined) {
    if (
      rule === 'sort' ||
      rule === 'overlay' ||
      rule === 'ref' ||
      rule === 'limit' ||
      rule === 'param' ||
      rule === 'spec'
    ) {
      return new GraphQueryError(rule, message)
    }
  }
  if (kind === 'record' && rule !== undefined) {
    return new GraphRecordError(rule, message)
  }
  return split < 0 ? error : new Error(message)
}

function overlaysIn(node: GraphQueryNode, found: Set<string>): Set<string> {
  if (node.op === 'where') {
    found.add(node.overlay)
  }
  const children = [
    'input' in node ? node.input : undefined,
    'left' in node ? node.left : undefined,
    'right' in node ? node.right : undefined,
    'value' in node ? node.value : undefined,
    'body' in node ? node.body : undefined,
    'sources' in node ? node.sources : undefined,
    'targets' in node ? node.targets : undefined,
  ]
  for (const child of children) {
    if (child) {
      overlaysIn(child, found)
    }
  }
  return found
}

// JSON holds no big integers, so the native build writes one as `{ $bigint }`.
function revived(_: string, value: unknown): unknown {
  if (typeof value === 'object' && value !== null && '$bigint' in value && typeof value.$bigint === 'string') {
    return BigInt(value.$bigint)
  }
  return value
}

const NUMBERS = new Set(['depth', 'limit', 'k', 'budget', 'timeLimitMs', 'memoryLimit', 'waitedMs', 'maxDepth', 'maxNodes', 'maxParamValues'])

// JSON has no text for a non-finite number; the native build reads String(number).
function written(value: unknown): string {
  return JSON.stringify(value, (key, at: unknown) =>
    typeof at === 'number' && !Number.isFinite(at) && NUMBERS.has(key) ? String(at) : at,
  )
}

/** The query engine in its native build, over a document's JSON text. */
export class GraphQueryNativeEngine {
  private readonly engine: NativeEngineHandle
  private readonly sent = new Map<string, number>()
  private readonly kinds = new Set<string>()
  private turn: Promise<unknown> = Promise.resolve()

  constructor(
    native: GraphQueryNative,
    readonly spec: GraphSpec,
    document: Uint8Array,
    readonly host: GraphQueryNativeHost = {},
  ) {
    try {
      this.engine = new native.NativeEngine(
        nativeSpec(spec),
        document,
        host.overlays !== undefined,
        [...(host.unresolvedOverlays ?? [])],
      )
    } catch (error) {
      throw rethrown(error)
    }
  }

  private learnKinds(names: Iterable<string>): void {
    const kinds: Record<string, string> = {}
    for (const name of names) {
      const kind = this.host.overlays?.subjectOf(name)
      if (kind !== undefined && !this.kinds.has(name)) {
        this.kinds.add(name)
        kinds[name] = kind
      }
    }
    this.engine.overlayKinds(kinds)
  }

  compile(node: GraphQueryNode | QueryExpr<GraphQuerySort>, limits?: GraphQueryLimits): GraphQueryPlan {
    const at = 'node' in node ? node.node : node
    this.learnKinds(overlaysIn(at, new Set()))
    try {
      const { sort, params } = this.engine.compile(written(at), limits ? written(limits) : null)
      return new GraphQueryPlan(at, sortOf(sort), params)
    } catch (error) {
      throw rethrown(error)
    }
  }

  // Sends the values of each overlay a run may read, once per revision.
  private async sendOverlays(node: GraphQueryNode): Promise<void> {
    const { overlays, unresolvedOverlays = [] } = this.host
    if (!overlays) {
      return
    }
    const names = overlaysIn(node, new Set(unresolvedOverlays))
    this.learnKinds(names)
    const { revision } = overlays
    for (const name of names) {
      if (this.sent.get(name) === revision) {
        continue
      }
      const starts = [0]
      const paths: number[] = []
      const texts: string[] = []
      await overlays.forEachText(name, (positions, text) => {
        paths.push(...positions)
        starts.push(paths.length)
        texts.push(text)
      })
      this.engine.overlayValues(name, Uint32Array.from(starts), Int32Array.from(paths), texts)
      this.sent.set(name, revision)
    }
    this.engine.overlayRevision(revision)
  }

  /**
   * Fails with a result, not a throw, for what the query or the data rule
   * out. Runs go one at a time, each timed from when it was asked.
   */
  run(plan: GraphQueryPlan, options: GraphRunOptions = {}): Promise<NativeQueryResult> {
    const asked = performance.now()
    const turn = this.turn.then(() => this.runNow(plan, options, asked))
    this.turn = turn.catch(() => undefined)
    return turn
  }

  private async runNow(plan: GraphQueryPlan, options: GraphRunOptions, asked: number): Promise<NativeQueryResult> {
    await this.sendOverlays(plan.node)
    const params: GraphQueryParams = options.params ?? {}
    const sent = {
      params,
      budget: options.budget ?? 100_000_000,
      timeLimitMs: options.timeLimitMs,
      memoryLimit: options.memoryLimit,
      limits: options.limits ?? GRAPH_QUERY_LIMITS,
      waitedMs: performance.now() - asked,
    }
    try {
      const text = await this.engine.run(written(plan.node), [...plan.params], written(sent))
      const parsed: NativeQueryResult = JSON.parse(text, revived)
      return parsed
    } catch (error) {
      throw rethrown(error)
    }
  }
}

function sortOf(sort: string): GraphQuerySort {
  switch (sort) {
    case 'nodes':
    case 'subgraphs':
    case 'paths':
    case 'counts':
    case 'intos':
    case 'chains':
    case 'rewrites':
      return sort
  }
  if (sort.startsWith('subjects:') || sort.startsWith('occurrences:')) {
    const [prefix, kind] = [sort.slice(0, sort.indexOf(':')), sort.slice(sort.indexOf(':') + 1)]
    return prefix === 'subjects' ? `subjects:${kind}` : `occurrences:${kind}`
  }
  throw new Error(`The native build answers sort ${sort}`)
}
