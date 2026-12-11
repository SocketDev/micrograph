import { createRequire } from 'node:module'
import { resolve } from 'node:path'

import type { GraphOccurrences, GraphQueryEnd, GraphQueryValue } from './graph-query.js'

export const GRAPH_QUERY_NATIVE_VERSION = '0.0.1'

export type NativeListOptions = {
  readonly budget: number
  readonly timeLimitMs?: number
  readonly memoryLimit?: number
  readonly waitedMs: number
}

export type NativeSubjects = { paths(options: NativeListOptions): Promise<string> }

export type NativeUniverse = { nodes(options: NativeListOptions): Promise<string> }

/** A chunk's JSON, naming its own sets and universes by their index here. */
export type NativeChunk = {
  readonly json: string
  readonly sets: readonly NativeSubjects[]
  readonly universes: readonly NativeUniverse[]
}

export type NativeCursor = { next(maxBytes?: number, largestBytes?: number): Promise<NativeChunk>; close(): void }

export type NativeEngine = {
  overlayKinds(kinds: Record<string, string>): void
  overlayRevision(revision: number): void
  overlayValues(name: string, starts: Uint32Array, paths: Int32Array, texts: string[]): void
  compile(node: string, limits: string | null): { readonly sort: string; readonly params: string[] }
  start(node: string, params: string[], options: string): Promise<NativeCursor>
  defaultMemoryLimit(): number
}

export type NativeSpec = { compiled(): string }

// Rows name stored nodes or each other, `~at` for row `at`. Each row is its kind and form, each of
// its kind's strings by its length in `text`, in turn, or -1 for none, then each of its form's
// lists by length and targets, which may repeat. Gives each row's node; refusals start
// `record:<rule>` or `error:` and a newline, and leave the store as it was.
export type NativeBuilder = {
  readonly size: number
  commit(rows: Int32Array, text: string): Int32Array
}

export type NativeProblem = {
  readonly rule: string
  readonly block?: string
  readonly at?: number
  readonly detail: string
}

export type GraphQueryNative = {
  version(): string
  queryRules(): string[]
  // Compiles a spec's JSON text as `compileGraphSpec` compiles its value, also refusing duplicate
  // names and numbers beyond binary64; refusals start `spec:` and a newline.
  NativeSpec: new (spec: string) => NativeSpec
  NativeBuilder: new (spec: NativeSpec) => NativeBuilder
  NativeEngine: new (
    spec: NativeSpec,
    document: Uint8Array,
    hasOverlays: boolean,
    unresolvedOverlays: string[],
    unresolvedKinds: Record<string, string>,
  ) => NativeEngine
  // `graphCoreProblems` on a document's JSON text, read off the main thread: the bytes must not
  // change until it settles. Throws `text:` for text with an I-JSON break or nesting past
  // `GRAPH_MAX_DEPTH`, `error:` for other text that is no JSON.
  coreProblemsOf(spec: NativeSpec, document: Uint8Array): Promise<NativeProblem[]>
}

function isGraphQueryNative(value: unknown): value is GraphQueryNative {
  return (
    typeof value === 'object' &&
    value !== null &&
    'version' in value &&
    typeof value.version === 'function' &&
    'queryRules' in value &&
    typeof value.queryRules === 'function' &&
    'NativeSpec' in value &&
    typeof value.NativeSpec === 'function' &&
    'NativeBuilder' in value &&
    typeof value.NativeBuilder === 'function' &&
    'NativeEngine' in value &&
    typeof value.NativeEngine === 'function' &&
    'coreProblemsOf' in value &&
    typeof value.coreProblemsOf === 'function'
  )
}

/** Loads a native build, refusing one of another version. */
export function loadGraphQueryNative(path: string): GraphQueryNative {
  const loaded: unknown = createRequire(import.meta.url)(resolve(path))
  if (!isGraphQueryNative(loaded)) {
    throw new Error(`${path} is no micro-sbom native build`)
  }
  const version = loaded.version()
  if (version !== GRAPH_QUERY_NATIVE_VERSION) {
    throw new Error(`${path} is native ${version}, not ${GRAPH_QUERY_NATIVE_VERSION}`)
  }
  return loaded
}

// A set or universe of a native answer, by its index in the run's handles.
type NativeHandle = { readonly handle: number }

export type NativeSubjectSet = NativeHandle & { readonly kind: string; readonly complemented: boolean }

export type NativeUniverseRef = NativeHandle & { readonly key: string; readonly kind: number }

export type NativeQueryValue =
  | {
      readonly sort: 'nodes'
      readonly nodes: readonly number[]
      readonly complemented?: true
      readonly universe?: NativeUniverseRef
      readonly within?: string
    }
  | { readonly sort: 'subjects'; readonly set: NativeSubjectSet }
  | {
      readonly sort: 'occurrences'
      readonly occurrences: Omit<GraphOccurrences, 'reached' | 'crossed'> & {
        readonly reached: NativeSubjectSet
        readonly crossed: NativeSubjectSet
      }
    }
  | Extract<
      GraphQueryValue,
      {
        readonly sort: 'rewrites' | 'count' | 'shortest' | 'all' | 'reaches' | 'graph' | 'why' | 'variants' | 'explain'
      }
    >

export type NativeQueryChunk = { readonly chunk: 'items'; readonly value: NativeQueryValue } | GraphQueryEnd
