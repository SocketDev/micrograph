import {
  GraphCrossings,
  GraphIntoPathsError,
  GraphUnresolved,
  intoAnswers,
  passedFrom,
} from './graph-query-members.js'
import {
  type GraphQueryBudget,
  GraphQueryBudgetError,
  GraphQueryModel,
  GraphQueryWork,
  listOf,
} from './graph-query-model.js'
import { GraphOverlayIndex, cellOfPath } from './graph-query-overlays.js'
import {
  GraphPathsError,
  allPaths,
  condense,
  countPaths,
  pathsWith,
  shortest,
  subgraph,
} from './graph-query-paths.js'
import {
  ALL,
  ONLY,
  GraphComplementError,
  GraphSubjectSet,
  GraphSubjectSetBuilder,
  GraphSubjectSpace,
  GraphSubjectsError,
  combineSets,
  covers,
  liftTo,
  lowerTo,
} from './graph-query-subjects.js'
import {
  GraphSubjectIndex,
  GraphTreeMeter,
  graphSubjectGraph,
} from '../overlay/subject-index.js'

import type { GraphCount } from './graph-query-counts.js'
import { GraphShortestPaths, GraphShortestPathsError } from './graph-query-shortest.js'
import type { GraphCrossingEntry, GraphIntoAnswer, GraphSegment } from './graph-query-members.js'
import type { GraphOverlayView } from './graph-query-overlays.js'
import type { GraphConeCache, GraphSubgraph } from './graph-query-paths.js'
import type {
  GraphLift,
  GraphSetOperation,
} from './graph-query-subjects.js'
import type { GraphRecord } from '../graph/graph-records.js'
import type { GraphSpec, GraphWalk } from '../graph/graph-spec.js'

export type { GraphCrossingEntry, GraphSegment }

export type GraphQueryArg =
  | { readonly arg: 'literal'; readonly value: string }
  | { readonly arg: 'param'; readonly name: string }

export type GraphQueryNode =
  | {
      readonly op: 'nodes'
      readonly kind: string
      readonly field?: string
      readonly match?: GraphQueryArg
      readonly exact?: true
    }
  | {
      readonly op: 'follow' | 'listers'
      readonly input: GraphQueryNode
      readonly slot: string
      readonly kind: string
    }
  | {
      readonly op: 'subjects'
      readonly kind: string
      readonly field?: string
      readonly match?: GraphQueryArg
    }
  | { readonly op: 'under' | 'up'; readonly input: GraphQueryNode; readonly kind: string }
  | { readonly op: 'ends'; readonly input: GraphQueryNode }
  | {
      readonly op: 'where'
      readonly input: GraphQueryNode
      readonly overlay: string
      readonly test: 'eq' | 'exists'
      readonly equals?: unknown
      readonly negate: boolean
      readonly via?: string
    }
  | {
      readonly op: 'set'
      readonly operation: GraphSetOperation
      readonly left: GraphQueryNode
      readonly right: GraphQueryNode
    }
  | {
      readonly op: 'let'
      readonly name: string
      readonly value: GraphQueryNode
      readonly body: GraphQueryNode
    }
  | { readonly op: 'ref'; readonly name: string }
  | { readonly op: 'occurrences'; readonly kind: string; readonly input: GraphQueryNode }
  | { readonly op: 'direct' | 'reaching'; readonly input: GraphQueryNode }
  | {
      readonly op: 'steps' | 'reverseSteps'
      readonly walk: string
      readonly input: GraphQueryNode
      readonly depth?: number
    }
  | { readonly op: 'rewrites'; readonly walk: string; readonly input: GraphQueryNode }
  | {
      readonly op: 'subgraph'
      readonly walk: string
      readonly sources: GraphQueryNode
      readonly targets: GraphQueryNode
    }
  | { readonly op: 'shortest' | 'count' | 'allPaths'; readonly input: GraphQueryNode }
  | { readonly op: 'paths'; readonly input: GraphQueryNode; readonly limit: number }
  | {
      readonly op: 'into'
      readonly walk: string
      readonly targets: GraphQueryNode
      readonly entry: GraphCrossingEntry
    }
  | {
      readonly op: 'chains'
      readonly walk: string
      readonly targets: GraphQueryNode
      readonly k: number
      readonly entry: GraphCrossingEntry
      readonly total: boolean
      readonly together: boolean
    }

export type GraphQuerySort =
  | 'nodes'
  | 'subgraphs'
  | 'paths'
  | 'counts'
  | 'intos'
  | 'chains'
  | 'rewrites'
  | `subjects:${string}`
  | `occurrences:${string}`

export const GRAPH_QUERY_RULES = ['sort', 'overlay', 'ref', 'limit', 'param', 'spec'] as const

export type GraphQueryRule = (typeof GRAPH_QUERY_RULES)[number]

export function isGraphQueryRule(rule: string): rule is GraphQueryRule {
  return GRAPH_QUERY_RULES.some(known => known === rule)
}

export class GraphQueryError extends Error {
  constructor(
    readonly rule: GraphQueryRule,
    message: string,
  ) {
    super(message)
  }
}

export type GraphQueryLimits = {
  readonly maxDepth: number
  readonly maxNodes: number
  readonly maxParamValues: number
}

export const GRAPH_QUERY_BUDGET = 100_000_000

export const GRAPH_QUERY_LIMITS: GraphQueryLimits = {
  maxDepth: 64,
  maxNodes: 4096,
  maxParamValues: 100_000,
}

export class QueryExpr<S extends GraphQuerySort> {
  constructor(
    readonly node: GraphQueryNode,
    readonly sort: S,
  ) {}

  withNode(node: GraphQueryNode): QueryExpr<S> {
    return new QueryExpr(node, this.sort)
  }
}

export class NodesExpr extends QueryExpr<'nodes'> {
  constructor(node: GraphQueryNode) {
    super(node, 'nodes')
  }
  override withNode(node: GraphQueryNode): NodesExpr {
    return new NodesExpr(node)
  }
  /** The nodes of `kind` these list in `slot`. */
  follow(slot: string, kind: string): NodesExpr {
    return new NodesExpr({ op: 'follow', input: this.node, slot, kind })
  }
  /** The nodes of `kind` that list these in `slot`. */
  listers(slot: string, kind: string): NodesExpr {
    return new NodesExpr({ op: 'listers', input: this.node, slot, kind })
  }
  union(other: NodesExpr): NodesExpr {
    return new NodesExpr(setNode('union', this, other))
  }
  intersect(other: NodesExpr): NodesExpr {
    return new NodesExpr(setNode('intersect', this, other))
  }
  except(other: NodesExpr): NodesExpr {
    return new NodesExpr(setNode('except', this, other))
  }
}

export class OverlayTest {
  constructor(
    readonly overlay: string,
    readonly test: 'eq' | 'exists',
    readonly value: unknown,
    readonly negate: boolean,
    readonly via: string | undefined,
  ) {}
  not(): OverlayTest {
    return new OverlayTest(this.overlay, this.test, this.value, !this.negate, this.via)
  }
  /** Tests the subject the overlay names, lifted from the subject at hand. */
  on(via: string): OverlayTest {
    return new OverlayTest(this.overlay, this.test, this.value, this.negate, via)
  }
}

export class SubjectsExpr<K extends string> extends QueryExpr<`subjects:${K}`> {
  constructor(
    node: GraphQueryNode,
    readonly kind: K,
  ) {
    super(node, `subjects:${kind}`)
  }
  override withNode(node: GraphQueryNode): SubjectsExpr<K> {
    return new SubjectsExpr(node, this.kind)
  }
  where(test: OverlayTest): SubjectsExpr<K> {
    return new SubjectsExpr(
      {
        op: 'where',
        input: this.node,
        overlay: test.overlay,
        test: test.test,
        ...(test.test === 'eq' ? { equals: test.value } : {}),
        negate: test.negate,
        ...(test.via ? { via: test.via } : {}),
      },
      this.kind,
    )
  }
  /** The subjects of `kind` above these. */
  up<To extends string>(kind: To): SubjectsExpr<To> {
    return new SubjectsExpr({ op: 'up', input: this.node, kind }, kind)
  }
  /** The subjects of `kind` below these. */
  under<To extends string>(kind: To): SubjectsExpr<To> {
    return new SubjectsExpr({ op: 'under', input: this.node, kind }, kind)
  }
  /** The nodes these subjects end in. */
  ends(): NodesExpr {
    return new NodesExpr({ op: 'ends', input: this.node })
  }
  union(other: SubjectsExpr<K>): SubjectsExpr<K> {
    return new SubjectsExpr(setNode('union', this, other), this.kind)
  }
  intersect(other: SubjectsExpr<K>): SubjectsExpr<K> {
    return new SubjectsExpr(setNode('intersect', this, other), this.kind)
  }
  except(other: SubjectsExpr<K>): SubjectsExpr<K> {
    return new SubjectsExpr(setNode('except', this, other), this.kind)
  }
}

export class OccurrencesExpr<K extends string> extends QueryExpr<`occurrences:${K}`> {
  constructor(
    node: GraphQueryNode,
    readonly kind: K,
  ) {
    super(node, `occurrences:${kind}`)
  }
  override withNode(node: GraphQueryNode): OccurrencesExpr<K> {
    return new OccurrencesExpr(node, this.kind)
  }
  /** Only where a walk's roots list the nodes. */
  direct(): OccurrencesExpr<K> {
    return new OccurrencesExpr({ op: 'direct', input: this.node }, this.kind)
  }
  /** The subjects that reach the nodes, through crossings as well. */
  reaching(): SubjectsExpr<K> {
    return new SubjectsExpr({ op: 'reaching', input: this.node }, this.kind)
  }
}

export class SubgraphsExpr extends QueryExpr<'subgraphs'> {
  constructor(node: GraphQueryNode) {
    super(node, 'subgraphs')
  }
  override withNode(node: GraphQueryNode): SubgraphsExpr {
    return new SubgraphsExpr(node)
  }
  shortest(): QueryExpr<'paths'> {
    return new QueryExpr({ op: 'shortest', input: this.node }, 'paths')
  }
  count(): QueryExpr<'counts'> {
    return new QueryExpr({ op: 'count', input: this.node }, 'counts')
  }
  paths(limit: number): QueryExpr<'paths'> {
    return new QueryExpr({ op: 'paths', input: this.node, limit }, 'paths')
  }
  allPaths(): QueryExpr<'paths'> {
    return new QueryExpr({ op: 'allPaths', input: this.node }, 'paths')
  }
}

function setNode<S extends GraphQuerySort>(
  operation: GraphSetOperation,
  left: QueryExpr<S>,
  right: QueryExpr<S>,
): GraphQueryNode {
  return { op: 'set', operation, left: left.node, right: right.node }
}

function argOf(value: string | GraphQueryArg): GraphQueryArg {
  return typeof value === 'string' ? { arg: 'literal', value } : value
}

function matchOf(
  field: string | undefined,
  match: string | GraphQueryArg | undefined,
): { field?: string; match?: GraphQueryArg } {
  return field === undefined || match === undefined
    ? {}
    : { field, match: argOf(match) }
}

export const Q = {
  param(name: string): GraphQueryArg {
    return { arg: 'param', name }
  },
  /** The nodes of a kind, or those whose identity field matches a glob. */
  nodes(kind: string, field?: string, match?: string | GraphQueryArg): NodesExpr {
    return new NodesExpr({ op: 'nodes', kind, ...matchOf(field, match) })
  },
  /** The nodes of a kind whose identity field is one of the values given. */
  named(kind: string, field: string, value: string | GraphQueryArg): NodesExpr {
    return new NodesExpr({ op: 'nodes', kind, field, match: argOf(value), exact: true })
  },
  /** The subjects of a kind, or those whose anchor's identity field matches a glob. */
  subjects<K extends string>(
    kind: K,
    field?: string,
    match?: string | GraphQueryArg,
  ): SubjectsExpr<K> {
    return new SubjectsExpr({ op: 'subjects', kind, ...matchOf(field, match) }, kind)
  },
  /** Where the walk that ends a subject kind reaches the nodes. */
  occurrences<K extends string>(kind: K, nodes: NodesExpr): OccurrencesExpr<K> {
    return new OccurrencesExpr({ op: 'occurrences', kind, input: nodes.node }, kind)
  },
  steps(walk: string, nodes: NodesExpr, depth?: number): NodesExpr {
    return new NodesExpr({ op: 'steps', walk, input: nodes.node, ...(depth === undefined ? {} : { depth }) })
  },
  reverseSteps(walk: string, nodes: NodesExpr, depth?: number): NodesExpr {
    return new NodesExpr({
      op: 'reverseSteps',
      walk,
      input: nodes.node,
      ...(depth === undefined ? {} : { depth }),
    })
  },
  rewrites(walk: string, nodes: NodesExpr): QueryExpr<'rewrites'> {
    return new QueryExpr({ op: 'rewrites', walk, input: nodes.node }, 'rewrites')
  },
  subgraph<K extends string>(
    walk: string,
    sources: SubjectsExpr<K>,
    targets: NodesExpr,
  ): SubgraphsExpr {
    return new SubgraphsExpr({ op: 'subgraph', walk, sources: sources.node, targets: targets.node })
  },
  into(walk: string, targets: NodesExpr, entry: GraphCrossingEntry = 'all'): QueryExpr<'intos'> {
    return new QueryExpr({ op: 'into', walk, targets: targets.node, entry }, 'intos')
  },
  /**
   * Per target subject, the first `k` paths to it from each `into`, or from
   * all intos together, shortest first; with the exact total when asked.
   */
  chains(
    walk: string,
    targets: NodesExpr,
    k: number,
    options: { entry?: GraphCrossingEntry; total?: boolean; together?: boolean } = {},
  ): QueryExpr<'chains'> {
    return new QueryExpr(
      {
        op: 'chains',
        walk,
        targets: targets.node,
        k,
        entry: options.entry ?? 'all',
        total: options.total ?? false,
        together: options.together ?? false,
      },
      'chains',
    )
  },
  overlay(name: string): { eq(value: unknown): OverlayTest; exists(): OverlayTest } {
    return {
      eq: value => new OverlayTest(name, 'eq', value, false, undefined),
      exists: () => new OverlayTest(name, 'exists', undefined, false, undefined),
    }
  },
  let<
    V extends { withNode(node: GraphQueryNode): V; readonly node: GraphQueryNode },
    E extends { withNode(node: GraphQueryNode): E; readonly node: GraphQueryNode },
  >(name: string, value: V, body: (ref: V) => E): E {
    const made = body(value.withNode({ op: 'ref', name }))
    return made.withNode({ op: 'let', name, value: value.node, body: made.node })
  },
}

export type GraphOccurrences = {
  readonly kind: string
  readonly targets: readonly number[]
  readonly reached: GraphSubjectSet
  readonly crossed: GraphSubjectSet
  readonly into: readonly number[]
}

export type GraphNodes = {
  readonly sort: 'nodes'
  readonly nodes: readonly number[]
  // Every node of `universe` but `nodes`, which lie in it.
  readonly complemented?: true
  readonly universe?: GraphUniverse
  // The key of a universe `nodes` are known to lie in.
  readonly within?: string
}

// Keyed by how it is derived, so the engine lists each universe once.
export type GraphUniverse = {
  readonly key: string
  readonly kind: number
  readonly list: (work: GraphQueryWork) => Promise<readonly number[]>
  readonly holding: (nodes: readonly number[], work: GraphQueryWork) => Promise<ReadonlySet<number>>
}

export type GraphUniverseNodes = {
  readonly nodes: readonly number[]
  readonly has: ReadonlySet<number>
}

export type GraphRewriteUse = {
  readonly pair: number
  readonly from: number
  readonly to: number
  readonly sources: readonly number[]
}

export type GraphQueryValue =
  | GraphNodes
  | { readonly sort: 'subjects'; readonly set: GraphSubjectSet }
  | { readonly sort: 'occurrences'; readonly occurrences: GraphOccurrences }
  | { readonly sort: 'subgraphs'; readonly subgraphs: readonly GraphSubgraph[] }
  | {
      readonly sort: 'paths'
      readonly paths: readonly { readonly source: number; readonly path: readonly number[] }[]
    }
  | {
      readonly sort: 'counts'
      readonly counts: readonly { readonly source: number; readonly count: GraphCount }[]
    }
  | { readonly sort: 'intos'; readonly intos: readonly GraphIntoAnswer[] }
  | { readonly sort: 'chains'; readonly chains: readonly GraphChains[] }
  | { readonly sort: 'rewrites'; readonly rewrites: readonly GraphRewriteUse[] }

/** One target's first paths, from one `into` or, when absent, from all together. */
export type GraphChains = {
  readonly target: number
  readonly into?: number
  readonly paths: readonly (readonly GraphSegment[])[]
  readonly total?: GraphCount
}

// The unresolved nodes the search passed, each of which may hide matches.
export type GraphQueryProblem = { readonly kind: 'unresolved'; readonly nodes: readonly number[] }

export type GraphQueryFailure = {
  readonly kind: GraphQueryBudget | 'unanswerable' | 'query'
  readonly message: string
}

// `held`: the values the run's new cache entries hold.
export type GraphQueryStats = { readonly ms: number; readonly steps: number; readonly held: number }

export type GraphQueryOutcome =
  | { readonly ok: true; readonly value: GraphQueryValue }
  | { readonly ok: false; readonly error: GraphQueryFailure }

export type GraphQueryResult = GraphQueryOutcome & {
  readonly problems: readonly GraphQueryProblem[]
  readonly stats: GraphQueryStats
}

export type GraphQueryParams = Readonly<Record<string, string | readonly string[]>>

export type GraphRunOptions = {
  readonly params?: GraphQueryParams
  readonly budget?: number
  readonly timeLimitMs?: number
  readonly memoryLimit?: number
  readonly limits?: GraphQueryLimits
}

/** The failure a run reports for an error, or none for one it rethrows. */
export function graphQueryFailureOf(error: unknown): GraphQueryFailure | undefined {
  if (error instanceof GraphQueryBudgetError) {
    return { kind: error.budget, message: error.message }
  }
  if (
    error instanceof GraphPathsError ||
    error instanceof GraphIntoPathsError ||
    error instanceof GraphShortestPathsError
  ) {
    return { kind: 'steps', message: error.message }
  }
  if (error instanceof GraphComplementError || error instanceof GraphSubjectsError) {
    return { kind: 'unanswerable', message: error.message }
  }
  if (error instanceof GraphQueryError) {
    return { kind: 'query', message: error.message }
  }
  return undefined
}

export class GraphQueryPlan {
  constructor(
    readonly node: GraphQueryNode,
    readonly sort: GraphQuerySort,
    readonly params: readonly string[],
  ) {}
}

export function globMatches(glob: string, text: string): boolean {
  let pattern = '^'
  for (const char of glob) {
    pattern +=
      char === '*' ? '.*' : char === '?' ? '.' : char.replace(/[.+^${}()|[\]\\]/g, '\\$&')
  }
  return new RegExp(`${pattern}$`, 'su').test(text)
}

function sortedSet(
  operation: GraphSetOperation,
  left: readonly number[],
  right: readonly number[],
): number[] {
  const inRight = new Set(right)
  switch (operation) {
    case 'union':
      return [...new Set([...left, ...right])].sort((a, b) => a - b)
    case 'intersect':
      return left.filter(at => inRight.has(at))
    case 'except':
      return left.filter(at => !inRight.has(at))
  }
}

/** Decides each node's sort and the params it reads, refusing what cannot run. */
export function compileGraphQuery(
  spec: GraphSpec,
  node: GraphQueryNode,
  overlayKind: (name: string) => string | undefined,
  limits: GraphQueryLimits = GRAPH_QUERY_LIMITS,
): GraphQueryPlan {
  const params = new Set<string>()
  let count = 0
  const subjectKind = (kind: string) => {
    if (!spec.subjects.has(kind)) {
      throw new GraphQueryError('spec', `The spec has no subject kind ${kind}`)
    }
    return kind
  }
  const nodeKind = (kind: string) => {
    if (!spec.kindIndex.has(kind)) {
      throw new GraphQueryError('spec', `The spec has no kind ${kind}`)
    }
  }
  const walkOf = (name: string) => {
    if (!spec.walks.has(name)) {
      throw new GraphQueryError('spec', `The spec has no walk ${name}`)
    }
  }
  const arg = (value: GraphQueryArg | undefined) => {
    if (value?.arg === 'param') {
      params.add(value.name)
    }
  }
  const expect = (found: GraphQuerySort, wanted: GraphQuerySort | 'subjects', op: string) => {
    if (wanted === 'subjects' ? !found.startsWith('subjects:') : found !== wanted) {
      throw new GraphQueryError('sort', `${op} takes ${wanted}, not ${found}`)
    }
  }
  const scopes: Map<string, GraphQuerySort>[] = [new Map()]
  const sortOf = (at: GraphQueryNode, depth: number): GraphQuerySort => {
    if (depth > limits.maxDepth) {
      throw new GraphQueryError('limit', `The query nests deeper than ${limits.maxDepth}`)
    }
    if (++count > limits.maxNodes) {
      throw new GraphQueryError('limit', `The query has more than ${limits.maxNodes} nodes`)
    }
    const child = (next: GraphQueryNode) => sortOf(next, depth + 1)
    switch (at.op) {
      case 'nodes':
        nodeKind(at.kind)
        arg(at.match)
        return 'nodes'
      case 'follow':
      case 'listers':
        nodeKind(at.kind)
        expect(child(at.input), 'nodes', at.op)
        return 'nodes'
      case 'subjects':
        arg(at.match)
        return `subjects:${subjectKind(at.kind)}`
      case 'under':
      case 'up':
        expect(child(at.input), 'subjects', at.op)
        return `subjects:${subjectKind(at.kind)}`
      case 'ends':
        expect(child(at.input), 'subjects', at.op)
        return 'nodes'
      case 'where': {
        const sort = child(at.input)
        expect(sort, 'subjects', 'where')
        const kind = overlayKind(at.overlay)
        if (kind === undefined) {
          throw new GraphQueryError('overlay', `No overlay ${at.overlay} names subjects`)
        }
        const tested = at.via === undefined ? sort.slice('subjects:'.length) : subjectKind(at.via)
        if (kind !== tested) {
          throw new GraphQueryError('overlay', `Overlay ${at.overlay} names ${kind} subjects, not ${tested}`)
        }
        return sort
      }
      case 'set': {
        const left = child(at.left)
        const right = child(at.right)
        if (left !== right || !(left === 'nodes' || left.startsWith('subjects:'))) {
          throw new GraphQueryError('sort', `${at.operation} of ${left} and ${right}`)
        }
        return left
      }
      case 'let': {
        const value = child(at.value)
        scopes.push(new Map([...(scopes[scopes.length - 1] ?? []), [at.name, value]]))
        const body = child(at.body)
        scopes.pop()
        return body
      }
      case 'ref': {
        const bound = scopes[scopes.length - 1]?.get(at.name)
        if (!bound) {
          throw new GraphQueryError('ref', `${at.name} is not bound`)
        }
        return bound
      }
      case 'occurrences':
        subjectKind(at.kind)
        expect(child(at.input), 'nodes', at.op)
        return `occurrences:${at.kind}`
      case 'direct': {
        const sort = child(at.input)
        if (!sort.startsWith('occurrences:')) {
          throw new GraphQueryError('sort', `direct takes occurrences, not ${sort}`)
        }
        return sort
      }
      case 'reaching': {
        const sort = child(at.input)
        if (!sort.startsWith('occurrences:')) {
          throw new GraphQueryError('sort', `reaching takes occurrences, not ${sort}`)
        }
        return `subjects:${sort.slice('occurrences:'.length)}`
      }
      case 'steps':
      case 'reverseSteps':
        walkOf(at.walk)
        expect(child(at.input), 'nodes', at.op)
        return 'nodes'
      case 'rewrites':
        walkOf(at.walk)
        expect(child(at.input), 'nodes', at.op)
        return 'rewrites'
      case 'subgraph':
        walkOf(at.walk)
        expect(child(at.sources), 'subjects', at.op)
        expect(child(at.targets), 'nodes', at.op)
        return 'subgraphs'
      case 'paths':
        if (!Number.isSafeInteger(at.limit) || at.limit < 1) {
          throw new GraphQueryError('limit', `paths takes a positive whole limit, not ${at.limit}`)
        }
        expect(child(at.input), 'subgraphs', at.op)
        return 'paths'
      case 'shortest':
      case 'allPaths':
        expect(child(at.input), 'subgraphs', at.op)
        return 'paths'
      case 'count':
        expect(child(at.input), 'subgraphs', at.op)
        return 'counts'
      case 'into':
        walkOf(at.walk)
        expect(child(at.targets), 'nodes', at.op)
        return 'intos'
      case 'chains':
        walkOf(at.walk)
        if (!spec.walks.get(at.walk)?.cross) {
          throw new GraphQueryError('spec', `Walk ${at.walk} crosses into nothing`)
        }
        if (!Number.isSafeInteger(at.k) || at.k < 1) {
          throw new GraphQueryError('limit', `chains takes a positive whole k, not ${at.k}`)
        }
        expect(child(at.targets), 'nodes', at.op)
        return 'chains'
    }
  }
  const sort = sortOf(node, 0)
  return new GraphQueryPlan(node, sort, [...params].sort())
}

/**
 * The unresolved nodes one query's search passed through: each may hide
 * matches the answer cannot hold.
 */
export class GraphCaveat {
  private readonly found = new Set<number>()

  constructor(
    private readonly unresolved: (walk: string) => Promise<{
      model: GraphQueryModel
      unresolved: GraphUnresolved
    }>,
  ) {}

  async passedFrom(walk: string, sources: Iterable<number>): Promise<void> {
    const { model, unresolved } = await this.unresolved(walk)
    for (const source of sources) {
      for (const node of unresolved.hits.get(model.identityOf[source] ?? -1) ?? []) {
        this.found.add(node)
      }
    }
  }

  async passedNodes(walk: string, nodes: Iterable<number>): Promise<void> {
    const { unresolved } = await this.unresolved(walk)
    const marked = new Set(unresolved.nodes)
    for (const node of nodes) {
      if (marked.has(node)) {
        this.found.add(node)
      }
    }
  }

  async passedEverything(walk: string): Promise<void> {
    for (const node of (await this.unresolved(walk)).unresolved.nodes) {
      this.found.add(node)
    }
  }

  add(nodes: Iterable<number>): void {
    for (const node of nodes) {
      this.found.add(node)
    }
  }

  get nodes(): number[] {
    return [...this.found].sort((a, b) => a - b)
  }
}

export type GraphQueryHost = {
  readonly overlays?: GraphOverlayView
  // Overlays naming what the host could not resolve: a walk node that is
  // such a subject, or names one, counts as unresolved beside the spec's flag.
  readonly unresolvedOverlays?: readonly string[]
}

function charged<T extends { readonly held: number }>(built: T, work: GraphQueryWork): T {
  work.hold(built.held)
  return built
}

// A run that fails, out of budget say, leaves nothing behind for the next;
// a run that waited on its build builds again within its own limits.
async function remembered<T>(
  cache: Map<string, Promise<T>>,
  key: string,
  compute: () => Promise<T>,
): Promise<T> {
  const found = cache.get(key)
  if (found) {
    try {
      return await found
    } catch {
      return remembered(cache, key, compute)
    }
  }
  const built = compute().catch((error: unknown) => {
    if (cache.get(key) === built) {
      cache.delete(key)
    }
    throw error
  })
  cache.set(key, built)
  return built
}

/** Queries over a document of any spec: its subjects, walks and overlays. */
export class GraphQueryEngine {
  readonly space: GraphSubjectSpace
  readonly overlayIndex: GraphOverlayIndex | undefined
  private readonly models = new Map<string, Promise<GraphQueryModel>>()
  private readonly crossings = new Map<string, Promise<GraphCrossings>>()
  private readonly ends = new Map<string, Promise<readonly number[]>>()
  private readonly universes = new Map<string, Promise<GraphUniverseNodes>>()
  // Per subject kind, how many subjects end in each end node asked about.
  readonly endTotals = new Map<string, Map<number, number>>()
  // Per slot name, the nodes that list each node in it; built on first use.
  readonly listersBySlot = new Map<string, Map<number, number[]>>()
  private readonly unresolved = new Map<string, Promise<GraphUnresolved>>()
  private unresolvedRevision = 0

  constructor(
    readonly spec: GraphSpec,
    readonly records: readonly (GraphRecord | undefined)[],
    readonly host: GraphQueryHost = {},
  ) {
    const graph = graphSubjectGraph(spec, records)
    this.space = new GraphSubjectSpace(
      spec,
      graph,
      new GraphSubjectIndex(graph, new GraphTreeMeter(), spec),
    )
    this.overlayIndex = host.overlays
      ? new GraphOverlayIndex(this.space, host.overlays)
      : undefined
  }

  // A cache entry is charged to the run that builds it, and dropped if that
  // run cannot hold it, so a retry pays for it again.
  model(walk: string, work: GraphQueryWork): Promise<GraphQueryModel> {
    return remembered(this.models, walk, () =>
      GraphQueryModel.load(this.spec, walk, this.records, work),
    )
  }

  private crossingsOf(walk: string, work: GraphQueryWork): Promise<GraphCrossings> {
    return remembered(this.crossings, walk, async () =>
      charged(await GraphCrossings.build(await this.model(walk, work), work), work),
    )
  }

  private async unresolvedOf(walk: string, work: GraphQueryWork) {
    const model = await this.model(walk, work)
    const revision = this.host.overlays?.revision ?? 0
    if (revision !== this.unresolvedRevision) {
      this.unresolved.clear()
      this.unresolvedRevision = revision
    }
    const unresolved = await remembered(this.unresolved, walk, async () =>
      charged(await GraphUnresolved.load(model, work, await this.unresolvedMarks(model)), work),
    )
    return { model, unresolved }
  }

  private async unresolvedMarks(model: GraphQueryModel): Promise<number[]> {
    const { overlays, unresolvedOverlays = [] } = this.host
    const subjects = new Set<number>()
    for (const name of unresolvedOverlays) {
      await overlays?.forEachText(name, positions => {
        subjects.add(positions[positions.length - 1] ?? -1)
      })
    }
    const sorted = [...subjects].sort((a, b) => a - b)
    const marked = sorted.filter(at => model.kinds[at] === model.walk.node)
    return [...marked, ...model.naming(sorted)]
  }

  compile(
    node: GraphQueryNode | QueryExpr<GraphQuerySort>,
    limits?: GraphQueryLimits,
  ): GraphQueryPlan {
    return compileGraphQuery(
      this.spec,
      'node' in node ? node.node : node,
      name => this.overlayIndex?.kindOf(name),
      limits,
    )
  }

  /** Fails with a result, not a throw, for what the query or the data rule out. */
  async run(plan: GraphQueryPlan, options: GraphRunOptions = {}): Promise<GraphQueryResult> {
    const work = new GraphQueryWork(
      'query',
      options.budget ?? GRAPH_QUERY_BUDGET,
      options.timeLimitMs,
      options.memoryLimit,
    )
    const caveat = new GraphCaveat(walk => this.unresolvedOf(walk, work))
    let outcome: GraphQueryOutcome
    try {
      outcome = { ok: true, value: await this.evaluate(plan, options, work, caveat) }
    } catch (error) {
      const failure = graphQueryFailureOf(error)
      if (!failure) {
        throw error
      }
      outcome = { ok: false, error: failure }
    }
    const unresolved = caveat.nodes
    return {
      ...outcome,
      problems: unresolved.length ? [{ kind: 'unresolved', nodes: unresolved }] : [],
      stats: { ms: work.ms, steps: work.spent, held: work.held },
    }
  }

  private async evaluate(
    plan: GraphQueryPlan,
    options: GraphRunOptions,
    work: GraphQueryWork,
    caveat: GraphCaveat,
  ): Promise<GraphQueryValue> {
    const limits = options.limits ?? GRAPH_QUERY_LIMITS
    const params = options.params ?? {}
    for (const name of plan.params) {
      const value = params[name]
      if (value === undefined) {
        throw new GraphQueryError('param', `No value for $${name}`)
      }
      if (typeof value !== 'string' && value.length > limits.maxParamValues) {
        throw new GraphQueryError('limit', `$${name} has more than ${limits.maxParamValues} values`)
      }
    }
    return new Evaluation(this, params, work, caveat).run(plan.node, new Map())
  }

  universeNodes(universe: GraphUniverse, work: GraphQueryWork): Promise<GraphUniverseNodes> {
    return remembered(this.universes, universe.key, async () => {
      const nodes = await universe.list(work)
      work.hold(2 * nodes.length)
      return { nodes, has: new Set(nodes) }
    })
  }

  async holding(
    universe: GraphUniverse,
    nodes: readonly number[],
    work: GraphQueryWork,
  ): Promise<ReadonlySet<number>> {
    if (this.universes.has(universe.key)) {
      return this.listedHolding(universe, nodes, work)
    }
    const { graph } = this.space
    return universe.holding(
      nodes.filter(node => graph.kindOf(node) === universe.kind),
      work,
    )
  }

  async listedHolding(
    universe: GraphUniverse,
    nodes: readonly number[],
    work: GraphQueryWork,
  ): Promise<ReadonlySet<number>> {
    const { has } = await this.universeNodes(universe, work)
    return new Set(nodes.filter(node => has.has(node)))
  }

  /** The nodes some subject of the kind ends in; listed once. */
  endsOf(kind: string, work: GraphQueryWork): Promise<readonly number[]> {
    return remembered(this.ends, kind, async () => {
      const ends = await this.listEnds(kind, work)
      work.hold(ends.length)
      return ends
    })
  }

  private async listEnds(kind: string, work: GraphQueryWork): Promise<readonly number[]> {
    const found = new Set<number>()
    if (this.space.shape(kind).paired) {
      await this.eachEnd(kind, work, end => found.add(end))
    } else {
      for await (const cell of this.space.allBut(GraphSubjectSet.universe(this.space, kind))) {
        found.add(cell.a)
      }
    }
    return [...found].sort((a, b) => a - b)
  }

  /** Visits each end once per anchor or prefix reaching it, with the subjects that adds. */
  async eachEnd(kind: string, work: GraphQueryWork, visit: (end: number, subjects: number) => void) {
    const { space } = this
    const { fixedEnds } = space.shape(kind)
    for (const a of space.graph.block(space.cellKinds(kind).a)) {
      const prefixes = space.total(kind, a)
      for (let index = 0; index < (fixedEnds ? Math.min(prefixes, 1) : prefixes); index++) {
        const ends = await space.ends(kind, a, space.prefixAt(kind, a, index))
        work.step(ends.length + 1)
        for (const end of ends) {
          visit(end, fixedEnds ? prefixes : 1)
        }
      }
    }
  }

  walkEnding(kind: string): GraphWalk {
    const levels = this.space.shape(kind).levels
    const last = levels[levels.length - 1]
    if (last?.type !== 'walk') {
      throw new GraphQueryError('spec', `No walk ends subject kind ${kind}`)
    }
    return last.walk
  }

  async crossingsFor(walk: string, work: GraphQueryWork): Promise<GraphCrossings> {
    return this.crossingsOf(walk, work)
  }

  unresolvedFor(walk: string, work: GraphQueryWork) {
    return this.unresolvedOf(walk, work)
  }
}

class Evaluation {
  constructor(
    readonly engine: GraphQueryEngine,
    readonly params: GraphQueryParams,
    readonly work: GraphQueryWork,
    readonly caveat: GraphCaveat,
  ) {}

  get space(): GraphSubjectSpace {
    return this.engine.space
  }

  private values(arg: GraphQueryArg): readonly string[] {
    if (arg.arg === 'literal') {
      return [arg.value]
    }
    const value = this.params[arg.name]
    if (value === undefined) {
      throw new GraphQueryError('param', `No value for $${arg.name}`)
    }
    return typeof value === 'string' ? [value] : value
  }

  private kindIndex(kind: string): number {
    const index = this.engine.spec.kindIndex.get(kind)
    if (index === undefined) {
      throw new GraphQueryError('spec', `The spec has no kind ${kind}`)
    }
    return index
  }

  private fieldOf(kind: number, field: string): number {
    const at = this.engine.spec.kinds[kind]?.strings.findIndex(each => each.name === field) ?? -1
    if (at < 0) {
      throw new GraphQueryError('spec', `Kind ${this.engine.spec.kinds[kind]?.name} has no field ${field}`)
    }
    return at
  }

  private roleOf(kind: number, slot: string): number {
    return this.engine.spec.kinds[kind]?.roles.indexOf(slot) ?? -1
  }

  private slotOf(kind: number, slot: string): number {
    const at = this.roleOf(kind, slot)
    if (at < 0) {
      throw new GraphQueryError('spec', `Kind ${this.engine.spec.kinds[kind]?.name} has no slot ${slot}`)
    }
    return at
  }

  private matching(
    kind: number,
    field: string | undefined,
    match: GraphQueryArg | undefined,
    exact = false,
  ) {
    const { graph } = this.space
    const nodes = graph.block(kind)
    if (field === undefined || match === undefined) {
      this.work.step(nodes.length)
      return [...nodes]
    }
    const at = this.fieldOf(kind, field)
    const globs = this.values(match)
    if (exact) {
      const wanted = new Set(globs)
      this.work.step(nodes.length)
      return nodes.filter(node => wanted.has(this.engine.records[node]?.strings[at] ?? ''))
    }
    return nodes.filter(node => {
      this.work.step(globs.length)
      const text = this.engine.records[node]?.strings[at] ?? ''
      return globs.some(glob => globMatches(glob, text))
    })
  }

  async run(at: GraphQueryNode, scope: Map<string, GraphQueryValue>): Promise<GraphQueryValue> {
    const run = (child: GraphQueryNode) => this.run(child, scope)
    const nodesOf = async (child: GraphQueryNode) => this.explicitNodes(await this.nodeValue(await run(child)))
    const setOf = async (child: GraphQueryNode) => {
      const value = await run(child)
      if (value.sort !== 'subjects') {
        throw new GraphQueryError('sort', `Expected subjects, not ${value.sort}`)
      }
      return value.set
    }
    const occurrencesOf = async (child: GraphQueryNode) => {
      const value = await run(child)
      if (value.sort !== 'occurrences') {
        throw new GraphQueryError('sort', `Expected occurrences, not ${value.sort}`)
      }
      return value.occurrences
    }
    const subgraphsOf = async (child: GraphQueryNode) => {
      const value = await run(child)
      if (value.sort !== 'subgraphs') {
        throw new GraphQueryError('sort', `Expected subgraphs, not ${value.sort}`)
      }
      return value.subgraphs
    }
    const subjects = (set: GraphSubjectSet): GraphQueryValue => ({ sort: 'subjects', set })
    const { space, work, caveat, engine } = this
    switch (at.op) {
      case 'nodes':
        return {
          sort: 'nodes',
          nodes: this.matching(this.kindIndex(at.kind), at.field, at.match, at.exact),
        }
      case 'follow':
      case 'listers':
        return this.followed(at, await this.nodeValue(await run(at.input)))
      case 'subjects': {
        if (at.field === undefined) {
          return subjects(GraphSubjectSet.universe(space, at.kind))
        }
        const out = new GraphSubjectSetBuilder(space, at.kind)
        const { a, b } = space.cellKinds(at.kind)
        for (const anchor of this.matching(a, at.field, at.match)) {
          if (b < 0) {
            out.add(anchor, -1, ALL, [])
          } else {
            for (const end of await space.ends(at.kind, anchor, space.prefixAt(at.kind, anchor, 0))) {
              out.add(anchor, end, ALL, [])
            }
          }
        }
        return subjects(out.done())
      }
      case 'up':
        return subjects(await liftTo(space, await setOf(at.input), at.kind, work))
      case 'under': {
        const set = await setOf(at.input)
        if (!set.complemented) {
          return subjects(await this.lowered(set, at.kind))
        }
        const lowered = await lowerTo(space, set.plain(), at.kind, work)
        await this.passedAllBelow(set, at.kind)
        return subjects(new GraphSubjectSet(at.kind, lowered.cells, true))
      }
      case 'ends':
        return this.ends(await setOf(at.input))
      case 'where':
        return subjects(await this.where(at, await setOf(at.input)))
      case 'set': {
        const left = await run(at.left)
        const right = await run(at.right)
        if (left.sort === 'subjects' && right.sort === 'subjects') {
          return subjects(combineSets(space, left.set, right.set, at.operation, work))
        }
        if (left.sort === 'nodes' && right.sort === 'nodes') {
          work.step(left.nodes.length + right.nodes.length)
          return this.combineNodes(at.operation, left, right)
        }
        throw new GraphQueryError('sort', `${at.operation} of ${left.sort} and ${right.sort}`)
      }
      case 'let': {
        const inner = new Map(scope)
        inner.set(at.name, await run(at.value))
        return this.run(at.body, inner)
      }
      case 'ref': {
        const value = scope.get(at.name)
        if (!value) {
          throw new GraphQueryError('ref', `${at.name} is not bound`)
        }
        return value
      }
      case 'occurrences': {
        const walk = engine.walkEnding(at.kind)
        await caveat.passedEverything(walk.name)
        return {
          sort: 'occurrences',
          occurrences: await this.occurrences(at.kind, await nodesOf(at.input)),
        }
      }
      case 'direct':
        return { sort: 'occurrences', occurrences: await this.direct(await occurrencesOf(at.input)) }
      case 'reaching': {
        const { reached, crossed } = await occurrencesOf(at.input)
        return subjects(combineSets(space, reached, crossed, 'union', work))
      }
      case 'steps':
      case 'reverseSteps': {
        const model = await engine.model(at.walk, this.work)
        const seeds = await nodesOf(at.input)
        const edges = at.op === 'steps' ? model.step : model.reverseStep
        if (at.op === 'reverseSteps') {
          await caveat.passedEverything(at.walk)
        }
        const depthOf = new Map<number, number>()
        const queue = [...new Set(seeds)]
        queue.forEach(seed => depthOf.set(seed, 0))
        const found: number[] = []
        for (let head = 0; head < queue.length; head++) {
          const node = queue[head] ?? 0
          const depth = depthOf.get(node) ?? 0
          if (depth > 0) {
            found.push(node)
          }
          if (at.depth !== undefined && depth >= at.depth) {
            continue
          }
          const next = listOf(edges, node)
          work.step(next.length + 1)
          for (const child of next) {
            if (!depthOf.has(child)) {
              depthOf.set(child, depth + 1)
              queue.push(child)
            }
          }
        }
        if (at.op === 'steps') {
          await caveat.passedNodes(at.walk, queue)
        }
        return { sort: 'nodes', nodes: found.sort((a, b) => a - b) }
      }
      case 'rewrites':
        return { sort: 'rewrites', rewrites: await this.rewrites(at.walk, await nodesOf(at.input)) }
      case 'subgraph': {
        const model = await engine.model(at.walk, this.work)
        const sources = await space.explicit(await setOf(at.sources), work)
        const targets = await nodesOf(at.targets)
        const anchors = [...new Set([...sources.cells.values()].map(cell => cell.a))].sort((a, b) => a - b)
        await caveat.passedFrom(at.walk, anchors)
        const cones: GraphConeCache = new Map()
        const found: GraphSubgraph[] = []
        for (const anchor of anchors) {
          const graph = subgraph(model, anchor, targets, work, cones)
          if (graph.targets.length) {
            found.push(graph)
          }
        }
        return { sort: 'subgraphs', subgraphs: found }
      }
      case 'shortest': {
        const found: { source: number; path: number[] }[] = []
        for (const graph of await subgraphsOf(at.input)) {
          const path = shortest(graph, work)
          if (path) {
            found.push({ source: graph.source, path })
          }
        }
        return { sort: 'paths', paths: found }
      }
      case 'count': {
        const found: { source: number; count: GraphCount }[] = []
        for (const graph of await subgraphsOf(at.input)) {
          found.push({ source: graph.source, count: (await countPaths(graph, work)).count })
        }
        return { sort: 'counts', counts: found }
      }
      case 'paths': {
        const found: { source: number; path: number[] }[] = []
        let left = at.limit
        for (const graph of await subgraphsOf(at.input)) {
          if (left <= 0) {
            break
          }
          for await (const path of pathsWith(graph, await condense(graph, work), graph.roots, left, work)) {
            found.push({ source: graph.source, path })
            left--
          }
        }
        return { sort: 'paths', paths: found }
      }
      case 'allPaths': {
        const found: { source: number; path: number[] }[] = []
        for (const graph of await subgraphsOf(at.input)) {
          for await (const path of allPaths(graph, work)) {
            found.push({ source: graph.source, path })
          }
        }
        return { sort: 'paths', paths: found }
      }
      case 'chains':
        return { sort: 'chains', chains: await this.chains(at, await nodesOf(at.targets)) }
      case 'into': {
        const { model, unresolved } = await engine.unresolvedFor(at.walk, work)
        const crossings = await engine.crossingsFor(at.walk, work)
        const targets = await nodesOf(at.targets)
        return {
          sort: 'intos',
          intos: await intoAnswers(model, crossings, unresolved, targets, work, at.entry),
        }
      }
    }
  }

  // Every target's paths are bounded before any is listed, so a listing is
  // never cut short.
  private async chains(
    at: Extract<GraphQueryNode, { op: 'chains' }>,
    targets: readonly number[],
  ): Promise<GraphChains[]> {
    const { engine, work, caveat } = this
    const { model, unresolved } = await engine.unresolvedFor(at.walk, work)
    const crossings = await engine.crossingsFor(at.walk, work)
    const built: { target: number; shortest: GraphShortestPaths; groups: number[][] }[] = []
    let bound = 0n
    for (const target of targets) {
      const nodes = model.naming([target])
      if (!nodes.length) {
        continue
      }
      const shortest = await GraphShortestPaths.build(model, crossings, nodes, work, at.entry, {
        total: at.total,
      })
      const intos = shortest.intos()
      const groups = at.together ? (intos.length ? [intos] : []) : intos.map(into => [into])
      for (const group of groups) {
        bound += shortest.bound(group, at.k)
      }
      built.push({ target, shortest, groups })
    }
    if (!work.affords(bound)) {
      throw new GraphShortestPathsError(bound, work.left)
    }
    const found: GraphChains[] = []
    for (const { target, shortest, groups } of built) {
      for (const group of groups) {
        const paths: GraphSegment[][] = []
        for await (const path of shortest.paths(group, at.k, work)) {
          paths.push(path)
        }
        let total: bigint | undefined
        for (const into of group) {
          caveat.add(passedFrom(model, crossings, unresolved, listOf(model.enter, into), work, at.entry))
          const each = shortest.total(into)
          total = each === undefined ? undefined : (total ?? 0n) + BigInt(each)
        }
        found.push({
          target,
          ...(at.together ? {} : { into: group[0] ?? -1 }),
          paths,
          ...(total === undefined ? {} : { total }),
        })
      }
    }
    return found
  }

  private async nodeValue(value: GraphQueryValue): Promise<GraphNodes> {
    if (value.sort !== 'nodes') {
      throw new GraphQueryError('sort', `Expected nodes, not ${value.sort}`)
    }
    return value
  }

  private async explicitNodes(value: GraphNodes): Promise<readonly number[]> {
    if (!value.complemented) {
      return value.nodes
    }
    const { nodes } = await this.universeNodes(value)
    this.work.step(nodes.length)
    return sortedSet('except', nodes, value.nodes)
  }

  private async followed(
    at: Extract<GraphQueryNode, { op: 'follow' | 'listers' }>,
    input: GraphNodes,
  ): Promise<GraphNodes> {
    const { graph } = this.space
    const kind = this.kindIndex(at.kind)
    const step = (nodes: readonly number[], work: GraphQueryWork) => {
      const found = new Set<number>()
      if (at.op === 'follow') {
        for (const node of nodes) {
          const targets = graph.targets(node, this.slotOf(graph.kindOf(node), at.slot))
          work.step(targets.length + 1)
          for (let index = 0; index < targets.length; index++) {
            const target = targets[index] ?? -1
            if (graph.kindOf(target) === kind) {
              found.add(target)
            }
          }
        }
      } else {
        const wanted = new Set(nodes)
        const slot = this.slotOf(kind, at.slot)
        for (const lister of graph.block(kind)) {
          const targets = graph.targets(lister, slot)
          work.step(targets.length + 1)
          for (let index = 0; index < targets.length; index++) {
            if (wanted.has(targets[index] ?? -1)) {
              found.add(lister)
            }
          }
        }
      }
      return [...found].sort((a, b) => a - b)
    }
    if (!input.complemented) {
      return { sort: 'nodes', nodes: step(input.nodes, this.work) }
    }
    const counterparts = (node: number, work: GraphQueryWork) => {
      const found = at.op === 'follow' ? this.backOf(node, at.slot, work) : this.forwardOf(node, at.slot)
      work.step(found.length + 1)
      return found
    }
    // All but A: the nodes whose every counterpart in the universe is in A.
    const left = new Set(input.nodes)
    const candidates = step(input.nodes, this.work)
    const around = candidates.map(node => counterparts(node, this.work))
    const unlisted = sortedUnique(around.flat().filter(node => !left.has(node)))
    const inUniverse = await this.holding(input, unlisted)
    const covered = candidates.filter((_, index) =>
      (around[index] ?? []).every(node => left.has(node) || !inUniverse.has(node)),
    )
    const universe: GraphUniverse = {
      key: `${input.universe?.key ?? ''} ${at.op} ${at.slot} ${at.kind}`,
      kind,
      list: async work =>
        step(input.universe ? (await this.engine.universeNodes(input.universe, work)).nodes : [], work),
      holding: async (nodes, work) => {
        const above = input.universe
        if (!above) {
          return new Set()
        }
        // Listing fails on a kind without the slot, so let it decide.
        if (at.op === 'follow' && this.roleOf(above.kind, at.slot) < 0) {
          return this.engine.listedHolding(universe, nodes, work)
        }
        const from = nodes.map(node => counterparts(node, work))
        const held = await this.engine.holding(above, sortedUnique(from.flat()), work)
        return new Set(nodes.filter((_, index) => from[index]?.some(node => held.has(node))))
      },
    }
    return { sort: 'nodes', nodes: covered, complemented: true, universe }
  }

  private backOf(node: number, slot: string, work: GraphQueryWork): readonly number[] {
    let index = this.engine.listersBySlot.get(slot)
    if (!index) {
      const { graph } = this.space
      index = new Map()
      for (let at = 0; at < graph.size; at++) {
        const kind = graph.kindOf(at)
        const role = kind < 0 ? -1 : this.roleOf(kind, slot)
        if (role < 0) {
          continue
        }
        const targets = graph.targets(at, role)
        for (let target = 0; target < targets.length; target++) {
          const listed = targets[target] ?? -1
          const listers = index.get(listed)
          if (listers) {
            listers.push(at)
          } else {
            index.set(listed, [at])
          }
        }
      }
      work.step(graph.size)
      let values = index.size
      for (const listers of index.values()) {
        values += listers.length
      }
      work.hold(values)
      this.engine.listersBySlot.set(slot, index)
    }
    return index.get(node) ?? []
  }

  private forwardOf(node: number, slot: string): number[] {
    const { graph } = this.space
    return Array.from(graph.targets(node, this.slotOf(graph.kindOf(node), slot)))
  }

  private async lowered(set: GraphSubjectSet, kind: string): Promise<GraphSubjectSet> {
    const walk = this.walkBelow(set.kind, kind)
    const anchors: number[] = []
    const lowered = await lowerTo(this.space, set, kind, this.work, anchor => {
      anchors.push(anchor)
    })
    if (walk) {
      await this.caveat.passedFrom(walk, anchors)
    }
    return lowered
  }

  private walkBelow(from: string, to: string): string | undefined {
    const levels = this.space.shape(to).levels
    const last = levels[levels.length - 1]
    return last?.type === 'walk' && from !== to ? last.walk.name : undefined
  }

  private async passedAllBelow(set: GraphSubjectSet, kind: string): Promise<void> {
    const walk = this.walkBelow(set.kind, kind)
    if (!walk) {
      return
    }
    if (this.space.cellKinds(kind).a !== this.space.cellKinds(set.kind).a) {
      await this.caveat.passedEverything(walk)
      return
    }
    const explicit = await this.space.explicit(set, this.work)
    await this.caveat.passedFrom(walk, [...explicit.cells.values()].map(cell => cell.a))
  }

  // The nodes subjects end in; for all but A, every end node but those whose
  // every subject is in A, which are among A's own.
  private async ends(set: GraphSubjectSet): Promise<GraphNodes> {
    const { space, work } = this
    const { paired } = space.shape(set.kind)
    const plainEnds = (cells: GraphSubjectSet) =>
      sortedUnique([...cells.cells.values()].map(cell => (paired ? cell.b : cell.a)))
    if (!set.complemented) {
      return { sort: 'nodes', nodes: plainEnds(set), within: endsKey(set.kind) }
    }
    const { kind } = set
    const kinds = space.cellKinds(kind)
    const universe: GraphUniverse = {
      key: endsKey(kind),
      kind: paired ? kinds.b : kinds.a,
      list: work => this.engine.endsOf(kind, work),
      holding: (nodes, work) => this.endsHolding(kind, nodes, work),
    }
    const left = new Map<number, number>()
    for (const cell of set.cells.values()) {
      const end = paired ? cell.b : cell.a
      left.set(end, (left.get(end) ?? 0) + space.count(set.kind, cell))
    }
    const candidates = [...left.keys()].sort((a, b) => a - b)
    const totals = await this.endTotals(set.kind, candidates, this.work)
    const covered = candidates.filter(node => (left.get(node) ?? 0) >= (totals.get(node) ?? 0))
    return { sort: 'nodes', nodes: covered, complemented: true, universe }
  }

  private async endsHolding(
    kind: string,
    nodes: readonly number[],
    work: GraphQueryWork,
  ): Promise<ReadonlySet<number>> {
    const totals = await this.endTotals(kind, nodes, work)
    return new Set(nodes.filter(node => (totals.get(node) ?? 0) > 0))
  }

  private async endTotals(
    kind: string,
    ends: readonly number[],
    work: GraphQueryWork,
  ): Promise<ReadonlyMap<number, number>> {
    const { space, engine } = this
    let totals = engine.endTotals.get(kind)
    if (!totals) {
      totals = new Map()
      engine.endTotals.set(kind, totals)
    }
    const known = totals
    const missing = ends.filter(node => !known.has(node))
    work.step(ends.length)
    if (!space.shape(kind).paired) {
      work.hold(2 * missing.length)
      for (const node of missing) {
        known.set(node, space.total(kind, node))
      }
      return known
    }
    const { levels } = space.shape(kind)
    const last = levels[levels.length - 1]
    if (last?.type === 'union') {
      for (const part of last.parts) {
        await this.caveat.passedEverything(part.walk.name)
      }
    } else if (last?.type === 'walk') {
      await this.caveat.passedEverything(last.walk.name)
    }
    if (!missing.length) {
      return known
    }
    const found = new Map<number, number>(missing.map(node => [node, 0]))
    if (last?.type === 'walk') {
      const model = await engine.model(last.walk.name, work)
      for (const [identity, reached] of await model.identityHits(missing, work)) {
        for (const source of model.sourcesOf(identity)) {
          const total = space.total(kind, source)
          for (const node of reached) {
            found.set(node, (found.get(node) ?? 0) + total)
          }
        }
      }
    } else {
      await engine.eachEnd(kind, work, (end, subjects) => {
        const total = found.get(end)
        if (total !== undefined) {
          found.set(end, total + subjects)
        }
      })
    }
    work.hold(2 * found.size)
    for (const [node, total] of found) {
      known.set(node, total)
    }
    return known
  }

  private universeNodes(value: GraphNodes): Promise<GraphUniverseNodes> {
    return value.universe
      ? this.engine.universeNodes(value.universe, this.work)
      : Promise.resolve({ nodes: [], has: new Set() })
  }

  private holding(value: GraphNodes, nodes: readonly number[]): Promise<ReadonlySet<number>> {
    return value.universe ? this.engine.holding(value.universe, nodes, this.work) : Promise.resolve(new Set())
  }

  // Complemented values are relative to their universe, so a listed node not
  // known to lie in it is tested against it.
  private async combineNodes(
    operation: GraphSetOperation,
    left: GraphNodes,
    right: GraphNodes,
  ): Promise<GraphNodes> {
    const nodes = (list: readonly number[], extra: Partial<GraphNodes> = {}): GraphNodes => ({
      ...extra,
      sort: 'nodes',
      nodes: list,
    })
    if (!left.complemented && !right.complemented) {
      const within =
        operation === 'union'
          ? left.within === right.within
            ? left.within
            : undefined
          : operation === 'intersect'
            ? (left.within ?? right.within)
            : left.within
      return nodes(sortedSet(operation, left.nodes, right.nodes), within === undefined ? {} : { within })
    }
    if (left.complemented && right.complemented && left.universe?.key !== right.universe?.key) {
      return this.combineNodes(operation, left, nodes(await this.explicitNodes(right)))
    }
    const universe = left.universe ?? right.universe
    const inUniverse = universe ? { within: universe.key } : {}
    const flipped = (list: readonly number[]) =>
      nodes(list, { complemented: true, ...(universe ? { universe } : {}) })
    if (left.complemented && right.complemented) {
      switch (operation) {
        case 'union':
          return flipped(sortedSet('intersect', left.nodes, right.nodes))
        case 'intersect':
          return flipped(sortedSet('union', left.nodes, right.nodes))
        case 'except':
          return nodes(sortedSet('except', right.nodes, left.nodes), inUniverse)
      }
    }
    const [all, listed] = left.complemented ? [left, right] : [right, left]
    const split = async (list: readonly number[]) => {
      if (listed.within !== undefined && listed.within === all.universe?.key) {
        return { inside: list, outside: [] }
      }
      const marks = await this.holding(all, list)
      return { inside: list.filter(at => marks.has(at)), outside: list.filter(at => !marks.has(at)) }
    }
    switch (operation) {
      case 'union': {
        const { outside } = await split(listed.nodes)
        if (outside.length) {
          return nodes(sortedSet('union', await this.explicitNodes(all), listed.nodes))
        }
        return flipped(sortedSet('except', all.nodes, listed.nodes))
      }
      case 'intersect':
        return nodes(sortedSet('except', (await split(listed.nodes)).inside, all.nodes), inUniverse)
      case 'except': {
        if (left.complemented) {
          return flipped(sortedSet('union', all.nodes, (await split(listed.nodes)).inside))
        }
        const { inside, outside } = await split(listed.nodes)
        const kept = sortedSet('union', sortedSet('intersect', inside, all.nodes), outside)
        return nodes(kept, outside.length ? {} : inUniverse)
      }
    }
  }

  // Each walk identity that reaches a target, read by its sources; and where
  // crossings carry the walk into the into-kind, the uses beyond them.
  async occurrences(kind: string, targets: readonly number[]): Promise<GraphOccurrences> {
    const { space, work, engine } = this
    const walk = engine.walkEnding(kind)
    const model = await engine.model(walk.name, this.work)
    const hits = await model.identityHits(targets, work)
    const reached = new GraphSubjectSetBuilder(space, kind)
    const bySource: [number, readonly number[]][] = []
    for (const [identity, nodes] of hits) {
      for (const source of model.sourcesOf(identity)) {
        bySource.push([source, nodes])
      }
    }
    for (const [source, nodes] of bySource.sort(([x], [y]) => x - y)) {
      for (const node of nodes) {
        work.step()
        reached.add(source, node, ALL, [])
      }
    }
    const crossed = new GraphSubjectSetBuilder(space, kind)
    const into = new Set<number>()
    if (walk.cross) {
      const crossings = await engine.crossingsFor(walk.name, work)
      const reaching = new Set(hits.keys())
      const pending: number[] = []
      const owned = (identity: number) => {
        for (const source of model.sourcesOf(identity)) {
          for (const owner of listOf(model.owners, source)) {
            pending.push(owner)
          }
        }
      }
      reaching.forEach(owned)
      const uses: [number, number][] = []
      for (let next = pending.pop(); next !== undefined; next = pending.pop()) {
        if (into.has(next)) {
          continue
        }
        into.add(next)
        work.step()
        for (const { identity, node } of crossings.byInto.get(next) ?? []) {
          work.step()
          for (const source of model.sourcesOf(identity)) {
            uses.push([source, node])
          }
          if (!reaching.has(identity)) {
            reaching.add(identity)
            owned(identity)
          }
        }
      }
      for (const [source, node] of uses.sort(([g, d], [h, e]) => g - h || d - e)) {
        crossed.add(source, node, ALL, [])
      }
    } else {
      for (const identity of hits.keys()) {
        for (const source of model.sourcesOf(identity)) {
          for (const owner of listOf(model.owners, source)) {
            into.add(owner)
          }
        }
      }
    }
    return {
      kind,
      targets,
      reached: reached.done(),
      crossed: crossed.done(),
      into: [...into].sort((a, b) => a - b),
    }
  }

  private async direct(occurrences: GraphOccurrences): Promise<GraphOccurrences> {
    const { space, work, engine } = this
    const model = await engine.model(engine.walkEnding(occurrences.kind).name, this.work)
    const out = new GraphSubjectSetBuilder(space, occurrences.kind)
    for (const cell of occurrences.reached.cells.values()) {
      work.step()
      if (listOf(model.roots, cell.a).includes(cell.b)) {
        out.add(cell.a, cell.b, cell.mode, cell.list)
      }
    }
    return {
      ...occurrences,
      reached: out.done(),
      crossed: GraphSubjectSet.empty(space, occurrences.kind),
      into: [],
    }
  }

  private async rewrites(walk: string, nodes: readonly number[]): Promise<GraphRewriteUse[]> {
    const model = await this.engine.model(walk, this.work)
    const wanted = new Set(nodes)
    const byPair = new Map<number, number[]>()
    for (let source = 0; source < model.size; source++) {
      const pairs = listOf(model.rewrites, source)
      this.work.step(pairs.length + 1)
      for (const pair of pairs) {
        if (wanted.has(model.pairFrom[pair] ?? -1)) {
          byPair.set(pair, [...(byPair.get(pair) ?? []), source])
        }
      }
    }
    return [...byPair]
      .sort(([x], [y]) => x - y)
      .map(([pair, sources]) => ({
        pair,
        from: model.pairFrom[pair] ?? -1,
        to: model.pairTo[pair] ?? -1,
        sources,
      }))
  }

  // Overlay values name subjects the document has, so the subjects of a
  // whole kind holding one are the matches, and with `via` the matches' own
  // subjects written out below them.
  private async where(
    at: Extract<GraphQueryNode, { op: 'where' }>,
    input: GraphSubjectSet,
  ): Promise<GraphSubjectSet> {
    const index = this.engine.overlayIndex
    if (!index) {
      throw new GraphQueryError('overlay', 'The engine has no overlays')
    }
    const { space, work } = this
    const matched = await index.matching(
      at.overlay,
      at.test === 'eq' ? { test: 'eq', value: at.equals } : { test: 'exists' },
      work,
    )
    const holding = !at.via
      ? combineSets(space, input, matched, 'intersect', work)
      : input.complemented
        ? combineSets(space, await this.below(input.kind, matched, at.via), input.plain(), 'except', work)
        : await this.semiJoin(input, matched, at.via)
    return at.negate ? combineSets(space, input, holding, 'except', work) : holding
  }

  private liftsTo(from: string, to: string): GraphLift[] {
    const path = this.space.liftPath(from, to)
    if (!path) {
      throw new GraphSubjectsError(`No lift takes ${from} subjects to ${to}`)
    }
    return path
  }

  private liftedPaths(steps: readonly GraphLift[], path: readonly number[]): number[][] {
    let paths: number[][] = [[...path]]
    for (const step of steps) {
      paths = paths.flatMap(each => this.space.liftedPaths(step, each))
    }
    return paths
  }

  private holds(set: GraphSubjectSet, path: readonly number[]): boolean {
    const { a, b, prefix } = cellOfPath(this.space, set.kind, path)
    const cell = set.cells.get(this.space.key(set.kind, a, b))
    return cell !== undefined && covers(cell, this.space.prefixIndex(set.kind, a, prefix))
  }

  /** The input subjects whose lifted subject is in `matched`. */
  private async semiJoin(input: GraphSubjectSet, matched: GraphSubjectSet, via: string) {
    const { space, work } = this
    const steps = this.liftsTo(input.kind, via)
    const out = new GraphSubjectSetBuilder(space, input.kind)
    for (const cell of input.cells.values()) {
      const indices = space.indices(input.kind, cell)
      work.step(indices.length)
      const kept = indices.filter(index =>
        this.liftedPaths(steps, space.pathOf(input.kind, cell, index)).some(path => this.holds(matched, path)),
      )
      out.add(cell.a, cell.b, ONLY, kept)
    }
    return out.done()
  }

  /** Every subject of `kind` whose lift to `via` is in `matched`. */
  private async below(kind: string, matched: GraphSubjectSet, via: string): Promise<GraphSubjectSet> {
    const { space, work } = this
    const steps = this.liftsTo(kind, via)
    const firstNotEnd = steps.findIndex(step => step.type !== 'end')
    if (firstNotEnd < 0) {
      return this.lowered(matched, kind)
    }
    if (firstNotEnd > 0) {
      throw new GraphSubjectsError(`Finding every ${kind} under ${via} subjects`)
    }
    const [first] = steps
    const middle = first?.to ?? via
    const middleSet = middle === via ? matched : await this.lowered(matched, middle)
    const { paired } = space.shape(middle)
    const ends = sortedUnique([...middleSet.cells.values()].map(cell => (paired ? cell.b : cell.a)))
    const targets =
      first?.type === 'reach' || first?.type === 'name'
        ? sortedUnique(ends.flatMap(end => this.backOf(end, this.slotName(first), this.work)))
        : ends
    if (!space.isPaired(kind)) {
      const out = new GraphSubjectSetBuilder(space, kind)
      const { a } = space.cellKinds(kind)
      for (const node of targets) {
        work.step()
        if (space.graph.kindOf(node) === a) {
          out.add(node, -1, ALL, [])
        }
      }
      return out.done()
    }
    const walk = this.engine.walkEnding(kind)
    await this.caveat.passedEverything(walk.name)
    const found = await this.occurrences(kind, targets)
    const out = new GraphSubjectSetBuilder(space, kind)
    for (const cell of found.reached.cells.values()) {
      const kept = space
        .indices(kind, cell)
        .filter(index => this.liftedPaths(first ? [first] : [], space.pathOf(kind, cell, index)).some(path => this.holds(middleSet, path)))
      work.step(kept.length + 1)
      out.add(cell.a, cell.b, ONLY, kept)
    }
    return out.done()
  }

  private slotName(lift: Extract<GraphLift, { type: 'reach' | 'name' }>): string {
    const { levels } = this.space.shape(lift.from)
    const end = levels[levels.length - 1]?.kind ?? -1
    return this.engine.spec.kinds[end]?.roles[lift.slot] ?? ''
  }
}

function endsKey(kind: string): string {
  return `ends ${kind}`
}

function sortedUnique(values: Iterable<number>): number[] {
  const sorted = Array.from(values).sort((a, b) => a - b)
  return sorted.filter((value, at) => at === 0 || value !== sorted[at - 1])
}

