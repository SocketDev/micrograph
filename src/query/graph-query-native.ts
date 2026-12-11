import { createRequire } from 'node:module'
import { resolve } from 'node:path'

import type { GraphPathTrie, GraphSpec, GraphSubjectLevel } from '../graph/graph-spec.js'
import type {
  GraphOccurrences,
  GraphQueryFailure,
  GraphQueryProblem,
  GraphQueryStats,
  GraphQueryValue,
  GraphSubgraph,
} from './graph-query.js'

export const GRAPH_QUERY_NATIVE_VERSION = '0.3.0'

export type NativeListOptions = {
  readonly budget: number
  readonly timeLimitMs?: number
  readonly memoryLimit?: number
  readonly waitedMs: number
}

export type NativeSubjects = { paths(options: NativeListOptions): Promise<string> }

export type NativeUniverse = { nodes(options: NativeListOptions): Promise<string> }

export type NativeRun = {
  readonly json: string
  readonly sets: readonly NativeSubjects[]
  readonly universes: readonly NativeUniverse[]
}

export type NativeEngine = {
  overlayKinds(kinds: Record<string, string>): void
  overlayRevision(revision: number): void
  overlayValues(name: string, starts: Uint32Array, paths: Int32Array, texts: string[]): void
  compile(node: string, limits: string | null): { readonly sort: string; readonly params: string[] }
  run(node: string, params: string[], options: string): Promise<NativeRun>
}

export type GraphQueryNative = {
  version(): string
  queryRules(): string[]
  NativeEngine: new (
    spec: string,
    document: Uint8Array,
    hasOverlays: boolean,
    unresolvedOverlays: string[],
    unresolvedKinds: Record<string, string>,
  ) => NativeEngine
}

function isGraphQueryNative(value: unknown): value is GraphQueryNative {
  return (
    typeof value === 'object' &&
    value !== null &&
    'version' in value &&
    typeof value.version === 'function' &&
    'queryRules' in value &&
    typeof value.queryRules === 'function' &&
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
    rules: { record: spec.rules.record, form: spec.rules.form, member: spec.rules.member, target: spec.rules.target },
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
    lifts: spec.lifts,
  })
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
  | {
      readonly sort: 'subgraphs'
      readonly subgraphs: readonly (Omit<GraphSubgraph, 'edges'> & {
        readonly edges: readonly (readonly [node: number, targets: readonly number[]])[]
      })[]
    }
  | Extract<
      GraphQueryValue,
      {
        readonly sort: 'paths' | 'counts' | 'intos' | 'chains' | 'rewrites' | 'count' | 'shortest' | 'all' | 'reaches' | 'graph'
      }
    >

export type NativeQueryResult = (
  | { readonly ok: true; readonly value: NativeQueryValue }
  | { readonly ok: false; readonly error: GraphQueryFailure }
) & { readonly problems: readonly GraphQueryProblem[]; readonly stats: GraphQueryStats }
