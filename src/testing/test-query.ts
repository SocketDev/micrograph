import { fileURLToPath } from 'node:url'

import { loadGraphQueryNative } from '../query/graph-query-native.js'
import { GraphQueryEngine, GraphQueryError } from '../query/graph-query.js'
import { documentOf } from './test-record-list.js'
import { answered, unwrapped } from './test-utils.js'

import type { GraphSpec } from '../graph/graph-spec.js'
import type {
  GraphQueryHost,
  GraphQueryResult,
  GraphQuerySort,
  GraphQueryValue,
  GraphRunOptions,
  GraphUniverse,
  QueryExpr,
} from '../query/graph-query.js'

export const NATIVE = loadGraphQueryNative(
  process.env['MICROGRAPH_NATIVE'] ?? fileURLToPath(new URL('../../target/micrograph-native.node', import.meta.url)),
)

export function documentText(doc: unknown): Uint8Array {
  return new TextEncoder().encode(JSON.stringify(doc))
}

export function queryEngine(spec: GraphSpec, doc: unknown, host: GraphQueryHost = {}): GraphQueryEngine {
  return new GraphQueryEngine(NATIVE, spec, documentText(documentOf(spec, doc)), host)
}

type ValueOf<S extends GraphQueryValue['sort']> = Extract<GraphQueryValue, { readonly sort: S }>

function isSort<S extends GraphQueryValue['sort']>(value: GraphQueryValue, sort: S): value is ValueOf<S> {
  return value.sort === sort
}

export async function valueOf<S extends GraphQueryValue['sort']>(
  engine: GraphQueryEngine,
  query: QueryExpr<GraphQuerySort>,
  sort: S,
  options: GraphRunOptions = {},
): Promise<{ value: ValueOf<S>; steps: number; caveat: readonly number[]; incomplete: readonly number[] }> {
  const result = await engine.run(engine.compile(query), options)
  const { value, caveat, incomplete } = answered(result)
  if (!isSort(value, sort)) {
    throw new Error(`Expected ${sort}, not ${value.sort}`)
  }
  return { value, steps: result.stats.steps, caveat, incomplete }
}

export async function subjectPaths(value: GraphQueryValue): Promise<readonly (readonly number[])[]> {
  if (value.sort !== 'subjects') {
    throw new Error(`Expected subjects, not ${value.sort}`)
  }
  return unwrapped(await value.set.paths())
}

export async function queryPaths(
  engine: GraphQueryEngine,
  query: QueryExpr<GraphQuerySort>,
): Promise<readonly (readonly number[])[]> {
  return subjectPaths((await valueOf(engine, query, 'subjects')).value)
}

export async function universeNodes(
  universe: GraphUniverse,
): Promise<{ nodes: readonly number[]; steps: number; held: number }> {
  const listing = await universe.nodes()
  return { nodes: unwrapped(listing), steps: listing.stats.steps, held: listing.stats.held }
}

/** A nodes answer listed: an all-but answer as its universe less its nodes. */
export async function listedNodes(value: GraphQueryValue): Promise<number[]> {
  if (value.sort !== 'nodes') {
    throw new Error(`Expected nodes, not ${value.sort}`)
  }
  if (!value.complemented) {
    return [...value.nodes]
  }
  if (!value.universe) {
    throw new Error('An all-but answer names its universe')
  }
  const out = new Set(value.nodes)
  return (await universeNodes(value.universe)).nodes.filter(node => !out.has(node))
}

export function refusal(compile: () => unknown): string | undefined {
  try {
    compile()
  } catch (error) {
    return error instanceof GraphQueryError ? error.rule : 'not a query error'
  }
  return undefined
}

// An answer with its sets and universes listed, to compare across engines.
export async function listedValue(value: GraphQueryValue): Promise<unknown> {
  switch (value.sort) {
    case 'nodes':
      return { sort: 'nodes', nodes: await listedNodes(value) }
    case 'subjects':
      return { sort: 'subjects', kind: value.set.kind, paths: await subjectPaths(value) }
    case 'occurrences': {
      const { reached, crossed, ...rest } = value.occurrences
      return {
        ...rest,
        reached: await subjectPaths({ sort: 'subjects', set: reached }),
        crossed: await subjectPaths({ sort: 'subjects', set: crossed }),
      }
    }
    default:
      return value
  }
}

export async function listedResult(result: GraphQueryResult): Promise<unknown> {
  return {
    ...(result.ok ? { value: await listedValue(result.value) } : { error: result.error }),
    problems: result.problems,
  }
}

