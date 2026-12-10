import { GraphQueryWork, graphQueryRecords } from '../query/graph-query-model.js'
import { GraphQueryEngine } from '../query/graph-query.js'
import { answered } from './test-utils.js'

import type { GraphSpec } from '../graph/graph-spec.js'
import type {
  GraphQueryHost,
  GraphQuerySort,
  GraphQueryValue,
  GraphRunOptions,
  GraphUniverse,
  QueryExpr,
} from '../query/graph-query.js'

export function queryEngine(spec: GraphSpec, doc: readonly unknown[], host: GraphQueryHost = {}): GraphQueryEngine {
  return new GraphQueryEngine(spec, graphQueryRecords(spec, doc), host)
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
): Promise<{ value: ValueOf<S>; steps: number; caveat: readonly number[] }> {
  const result = await engine.run(engine.compile(query), options)
  const { value, caveat } = answered(result)
  if (!isSort(value, sort)) {
    throw new Error(`Expected ${sort}, not ${value.sort}`)
  }
  return { value, steps: result.stats.steps, caveat }
}

/** The paths of a subjects answer, sorted. */
export async function subjectPaths(engine: GraphQueryEngine, value: GraphQueryValue): Promise<number[][]> {
  if (value.sort !== 'subjects') {
    throw new Error(`Expected subjects, not ${value.sort}`)
  }
  const found: number[][] = []
  for await (const path of value.set.paths(engine.space)) {
    found.push(path)
  }
  return found.sort((x, y) => x.join().localeCompare(y.join()))
}

/** The paths of the subjects a query answers, sorted. */
export async function queryPaths(engine: GraphQueryEngine, query: QueryExpr<GraphQuerySort>): Promise<number[][]> {
  return subjectPaths(engine, (await valueOf(engine, query, 'subjects')).value)
}

export async function universeNodes(
  engine: GraphQueryEngine,
  universe: GraphUniverse,
): Promise<{ nodes: readonly number[]; steps: number; held: number }> {
  const work = new GraphQueryWork('test', Infinity)
  const { nodes } = await engine.universeNodes(universe, work)
  return { nodes, steps: work.spent, held: work.held }
}

/** A nodes answer listed: an all-but answer as its universe less its nodes. */
export async function listedNodes(engine: GraphQueryEngine, value: GraphQueryValue): Promise<number[]> {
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
  return (await universeNodes(engine, value.universe)).nodes.filter(node => !out.has(node))
}
