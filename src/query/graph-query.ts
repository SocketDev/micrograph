import { engine } from '../engine/engine.js'
import { GraphRecordError, engineError } from '../graph/graph-errors.js'
import { graphDeclarationRecords } from '../overlay/overlay-declarations.js'
import { isJsonValue } from '../util/canonical-json.js'

import type { GraphSpec } from '../graph/graph-spec.js'
import type { GraphOverlaySpec } from '../overlay/overlay-registry.js'
import type {
  NativeEngine,
  NativeListOptions,
  NativeChunk,
  NativeCursor,
  NativeOverlayValues,
  NativeQueryChunk,
  NativeQueryValue,
  NativeSubjectSet,
  NativeUniverseRef,
} from './graph-query-native.js'

export type GraphSetOperation = 'union' | 'intersect' | 'except'

export type GraphCrossingEntry = 'all' | 'matching'

export type GraphQueryArg =
  | { readonly arg: 'literal'; readonly value: string }
  | { readonly arg: 'param'; readonly name: string }

export type GraphValueOrder = '<' | '<=' | '>' | '>='

/** A test of one overlay value: true or false of every value, false where its type does not fit. */
export type GraphValuePredicate =
  | { readonly pred: 'eq'; readonly value: unknown }
  | { readonly pred: 'in'; readonly values: readonly unknown[] }
  | { readonly pred: 'cmp'; readonly op: GraphValueOrder; readonly value: number }
  | { readonly pred: 'glob'; readonly match: GraphQueryArg }
  | { readonly pred: 'field'; readonly name: string; readonly test: GraphValuePredicate }
  | { readonly pred: 'any'; readonly test: GraphValuePredicate }
  | { readonly pred: 'and' | 'or'; readonly tests: readonly GraphValuePredicate[] }
  | { readonly pred: 'not'; readonly test: GraphValuePredicate }
  | { readonly pred: 'exists' }

export type GraphQueryNode =
  | {
      readonly op: 'nodes'
      readonly kind: string
      readonly field?: string
      readonly match?: GraphQueryArg
      readonly exact?: true
    }
  | { readonly op: 'follow'; readonly input: GraphQueryNode; readonly slot: string }
  | {
      readonly op: 'listers'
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
  | { readonly op: 'at'; readonly input: GraphQueryNode; readonly nodes: GraphQueryNode }
  | { readonly op: 'ends'; readonly input: GraphQueryNode }
  | {
      readonly op: 'where'
      readonly input: GraphQueryNode
      readonly overlay: string
      readonly test: 'eq' | 'exists' | 'match'
      readonly equals?: unknown
      readonly match?: GraphValuePredicate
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
  | { readonly op: 'count'; readonly input: GraphQueryNode }
  | { readonly op: 'depth'; readonly input: GraphQueryNode; readonly bySource: boolean }
  | { readonly op: 'dominators'; readonly input: GraphQueryNode; readonly bySource: boolean }
  | { readonly op: 'shortest'; readonly input: GraphQueryNode; readonly k: number }
  | {
      readonly op: 'paths'
      readonly walk: string
      readonly cross?: GraphCrossingEntry
      readonly sources: GraphQueryNode
      readonly targets: GraphQueryNode
      readonly within?: GraphQueryNode
    }
  | { readonly op: 'all' | 'reaches' | 'graph' | 'components' | 'sources'; readonly input: GraphQueryNode }
  | {
      readonly op: 'introducedBy'
      readonly packages: GraphQueryNode
      readonly cross?: GraphCrossingEntry
      readonly byPackage?: boolean
    }
  | { readonly op: 'variants'; readonly workspaces?: GraphQueryNode }
  | {
      readonly op: 'countBy'
      readonly input: GraphQueryNode
      readonly overlay: string
      readonly by?: readonly string[]
      readonly via?: string
      readonly subjects?: boolean
    }
  | {
      readonly op: 'dependents' | 'dependencies'
      readonly packages: GraphQueryNode
      readonly depth?: number
      readonly cross?: GraphCrossingEntry
      readonly within?: GraphQueryNode
    }
  | {
      readonly op: 'why'
      readonly packages: GraphQueryNode
      readonly k: number
      readonly sources?: GraphQueryNode
      readonly cross?: GraphCrossingEntry
      readonly within?: GraphQueryNode
      readonly total: boolean
      readonly bySource: boolean
    }
  | {
      readonly op: 'dropped'
      readonly packages: GraphQueryNode
      readonly sources?: GraphQueryNode
      readonly cross?: GraphCrossingEntry
      readonly bySource: boolean
    }
  | {
      readonly op: 'explain'
      readonly packages: GraphQueryNode
      readonly overlays: readonly string[]
      readonly sources?: GraphQueryNode
      readonly cross?: GraphCrossingEntry
    }

export type GraphQuerySort =
  | 'nodes'
  | 'rewrites'
  | 'count'
  | 'depth'
  | 'dominators'
  | 'shortest'
  | 'all'
  | 'reaches'
  | 'graph'
  | 'components'
  | 'why'
  | 'dropped'
  | 'variants'
  | 'countBy'
  | 'introducedBy'
  | 'explain'
  | `paths:${string}`
  | `subjects:${string}`
  | `occurrences:${string}`

export const GRAPH_QUERY_RULES = ['sort', 'overlay', 'ref', 'limit', 'param', 'spec', 'value'] as const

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
  /** The nodes these list in `slot`. */
  follow(slot: string): NodesExpr {
    return new NodesExpr({ op: 'follow', input: this.node, slot })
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

export type GraphOverlayTestOf =
  | { readonly test: 'exists' }
  | { readonly test: 'eq'; readonly equals: unknown }
  | { readonly test: 'match'; readonly match: GraphValuePredicate }

export class OverlayTest {
  constructor(
    readonly overlay: string,
    readonly of: GraphOverlayTestOf,
    readonly negate: boolean,
    readonly via: string | undefined,
  ) {}
  not(): OverlayTest {
    return new OverlayTest(this.overlay, this.of, !this.negate, this.via)
  }
  /** Tests the subject the overlay names, lifted from the subject at hand. */
  on(via: string): OverlayTest {
    return new OverlayTest(this.overlay, this.of, this.negate, via)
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
        ...test.of,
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
  /** Those whose position, at the level of one of the nodes' kinds, is one of the nodes. */
  at(nodes: NodesExpr): SubjectsExpr<K> {
    return new SubjectsExpr({ op: 'at', input: this.node, nodes: nodes.node }, this.kind)
  }
  /** Those whose last node is a root of the walk from the node before it. */
  direct(): SubjectsExpr<K> {
    return new SubjectsExpr({ op: 'direct', input: this.node }, this.kind)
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

/** The paths of a walk from sources to targets (§4.4), read through a selector. */
export class PathsExpr<W extends string> extends QueryExpr<`paths:${W}`> {
  constructor(
    node: GraphQueryNode,
    readonly walk: W,
  ) {
    super(node, `paths:${walk}`)
  }
  override withNode(node: GraphQueryNode): PathsExpr<W> {
    return new PathsExpr(node, this.walk)
  }
  count(): QueryExpr<'count'> {
    return new QueryExpr({ op: 'count', input: this.node }, 'count')
  }
  /** Per target, or per source and target with `bySource`, the fewest states of a path to it. */
  depth(options: { readonly bySource?: boolean } = {}): QueryExpr<'depth'> {
    return new QueryExpr({ op: 'depth', input: this.node, bySource: options.bySource ?? false }, 'depth')
  }
  /** Per target, or per source and target with `bySource`, the states every path to it passes, nearest first. */
  dominators(options: { readonly bySource?: boolean } = {}): QueryExpr<'dominators'> {
    return new QueryExpr({ op: 'dominators', input: this.node, bySource: options.bySource ?? false }, 'dominators')
  }
  /** The first `k` paths per source and target, in path order. */
  shortest(k: number): QueryExpr<'shortest'> {
    return new QueryExpr({ op: 'shortest', input: this.node, k }, 'shortest')
  }
  all(): QueryExpr<'all'> {
    return new QueryExpr({ op: 'all', input: this.node }, 'all')
  }
  reaches(): QueryExpr<'reaches'> {
    return new QueryExpr({ op: 'reaches', input: this.node }, 'reaches')
  }
  graph(): QueryExpr<'graph'> {
    return new QueryExpr({ op: 'graph', input: this.node }, 'graph')
  }
  /** The strongly connected components of the sources' graphs with a cycle, more states first. */
  components(): QueryExpr<'components'> {
    return new QueryExpr({ op: 'components', input: this.node }, 'components')
  }
  sources(): NodesExpr {
    return new NodesExpr({ op: 'sources', input: this.node })
  }
}

/** Tests of one overlay value, for `Q.overlay(name).match`. */
export const V = {
  eq(value: unknown): GraphValuePredicate {
    return { pred: 'eq', value }
  },
  in(values: readonly unknown[]): GraphValuePredicate {
    return { pred: 'in', values }
  },
  /** A number that compares so with `value`. */
  cmp(op: GraphValueOrder, value: number): GraphValuePredicate {
    return { pred: 'cmp', op, value }
  },
  /** A string matching the glob, or one of a param's globs. */
  glob(match: string | GraphQueryArg): GraphValuePredicate {
    return { pred: 'glob', match: argOf(match) }
  },
  /** An object with member `name`, which `test` holds for. */
  field(name: string, test: GraphValuePredicate): GraphValuePredicate {
    return { pred: 'field', name, test }
  },
  /** A list with an element `test` holds for. */
  any(test: GraphValuePredicate): GraphValuePredicate {
    return { pred: 'any', test }
  },
  and(...tests: readonly GraphValuePredicate[]): GraphValuePredicate {
    return { pred: 'and', tests }
  },
  or(...tests: readonly GraphValuePredicate[]): GraphValuePredicate {
    return { pred: 'or', tests }
  },
  not(test: GraphValuePredicate): GraphValuePredicate {
    return { pred: 'not', test }
  },
  exists(): GraphValuePredicate {
    return { pred: 'exists' }
  },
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
  matched: [] | [field: string, match: string | GraphQueryArg],
): { field?: string; match?: GraphQueryArg } {
  return matched.length === 0 ? {} : { field: matched[0], match: argOf(matched[1]) }
}

export const Q = {
  param(name: string): GraphQueryArg {
    return { arg: 'param', name }
  },
  /** The nodes of a kind, or those whose identity field matches a glob. */
  nodes(kind: string, ...matched: [] | [field: string, match: string | GraphQueryArg]): NodesExpr {
    return new NodesExpr({ op: 'nodes', kind, ...matchOf(matched) })
  },
  /** The nodes of a kind whose identity field is one of the values given. */
  named(kind: string, field: string, value: string | GraphQueryArg): NodesExpr {
    return new NodesExpr({ op: 'nodes', kind, field, match: argOf(value), exact: true })
  },
  /** The subjects of a kind, or those whose anchor's identity field matches a glob. */
  subjects<K extends string>(
    kind: K,
    ...matched: [] | [field: string, match: string | GraphQueryArg]
  ): SubjectsExpr<K> {
    return new SubjectsExpr({ op: 'subjects', kind, ...matchOf(matched) }, kind)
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
  /** Without `cross`, nothing is crossed; with `within`, every state of a path but its last is at one of its nodes. */
  paths<W extends string>(
    walk: W,
    sources: NodesExpr,
    targets: NodesExpr,
    cross?: GraphCrossingEntry,
    within?: NodesExpr,
  ): PathsExpr<W> {
    return new PathsExpr(
      {
        op: 'paths',
        walk,
        ...(cross === undefined ? {} : { cross }),
        sources: sources.node,
        targets: targets.node,
        ...(within === undefined ? {} : { within: within.node }),
      },
      walk,
    )
  },
  /** The `uses` subjects whose direct dependency brings in one of the packages; `uses` is the spec domain's. */
  introducedBy<K extends string>(uses: K, packages: NodesExpr, cross?: GraphCrossingEntry): SubjectsExpr<K> {
    return new SubjectsExpr(
      { op: 'introducedBy', packages: packages.node, ...(cross === undefined ? {} : { cross }) },
      uses,
    )
  },
  /** Per package with one, the `uses` subjects `introducedBy` gives for that package alone. */
  introducedByPackage(packages: NodesExpr, cross?: GraphCrossingEntry): QueryExpr<'introducedBy'> {
    return new QueryExpr(
      { op: 'introducedBy', packages: packages.node, ...(cross === undefined ? {} : { cross }), byPackage: true },
      'introducedBy',
    )
  },
  /** Packages named by a node with a path of 1 to `depth` edges, in one reading, to a dependency naming one of `packages`. */
  dependents(packages: NodesExpr, depth?: number, cross?: GraphCrossingEntry, within?: NodesExpr): NodesExpr {
    return new NodesExpr({
      op: 'dependents',
      packages: packages.node,
      ...(depth === undefined ? {} : { depth }),
      ...(cross === undefined ? {} : { cross }),
      ...(within === undefined ? {} : { within: within.node }),
    })
  },
  /** Packages named by a node with a path of 1 to `depth` edges, in one reading, from a dependency naming one of `packages`. */
  dependencies(packages: NodesExpr, depth?: number, cross?: GraphCrossingEntry, within?: NodesExpr): NodesExpr {
    return new NodesExpr({
      op: 'dependencies',
      packages: packages.node,
      ...(depth === undefined ? {} : { depth }),
      ...(cross === undefined ? {} : { cross }),
      ...(within === undefined ? {} : { within: within.node }),
    })
  },
  /** Per package, the first `k` paths to a dependency naming it; `sources` defaults to the domain walk's `into`, or `from`. */
  why(
    packages: NodesExpr,
    k: number,
    options: {
      readonly sources?: NodesExpr
      readonly cross?: GraphCrossingEntry
      readonly within?: NodesExpr
      readonly total?: boolean
      readonly bySource?: boolean
    } = {},
  ): QueryExpr<'why'> {
    const { sources, cross, within, total = false, bySource = false } = options
    return new QueryExpr(
      {
        op: 'why',
        packages: packages.node,
        k,
        ...(sources === undefined ? {} : { sources: sources.node }),
        ...(cross === undefined ? {} : { cross }),
        ...(within === undefined ? {} : { within: within.node }),
        total,
        bySource,
      },
      'why',
    )
  },
  /**
   * Per source, or for all of them as one without `bySource`, the nodes and packages its graph reaches only through a
   * dependency naming one of `packages`; `sources` defaults as in `why`.
   */
  dropped(
    packages: NodesExpr,
    options: { readonly sources?: NodesExpr; readonly cross?: GraphCrossingEntry; readonly bySource?: boolean } = {},
  ): QueryExpr<'dropped'> {
    const { sources, cross, bySource = false } = options
    return new QueryExpr(
      {
        op: 'dropped',
        packages: packages.node,
        ...(sources === undefined ? {} : { sources: sources.node }),
        ...(cross === undefined ? {} : { cross }),
        bySource,
      },
      'dropped',
    )
  },
  /**
   * Per key, the subjects of `input` holding a value of `overlay` with that key, then those holding none: the key is the
   * value, or with `by` the member it names; with `via`, the values of each subject's lift to that kind; with
   * `subjects`, each item's subjects too.
   */
  countBy(
    input: SubjectsExpr<string>,
    overlay: string,
    options: { readonly by?: readonly string[]; readonly via?: string; readonly subjects?: true } = {},
  ): QueryExpr<'countBy'> {
    const { by, via, subjects } = options
    return new QueryExpr(
      {
        op: 'countBy',
        input: input.node,
        overlay,
        ...(by === undefined ? {} : { by }),
        ...(via === undefined ? {} : { via }),
        ...(subjects === undefined ? {} : { subjects }),
      },
      'countBy',
    )
  },
  /** Per workspace subject, the packages named by two or more distinct dependencies it reads; `workspaces` defaults to all. */
  variants(workspaces?: SubjectsExpr<string>): QueryExpr<'variants'> {
    return new QueryExpr({ op: 'variants', ...(workspaces === undefined ? {} : { workspaces: workspaces.node }) }, 'variants')
  },
  /** Per package, the states and edges on a path to a dependency naming it, with the overlay values their subjects hold; `sources` defaults as in `why`. */
  explain(
    packages: NodesExpr,
    overlays: readonly string[] = [],
    options: { readonly sources?: NodesExpr; readonly cross?: GraphCrossingEntry } = {},
  ): QueryExpr<'explain'> {
    const { sources, cross } = options
    return new QueryExpr(
      {
        op: 'explain',
        packages: packages.node,
        overlays,
        ...(sources === undefined ? {} : { sources: sources.node }),
        ...(cross === undefined ? {} : { cross }),
      },
      'explain',
    )
  },
  overlay(name: string): { eq(value: unknown): OverlayTest; exists(): OverlayTest; match(test: GraphValuePredicate): OverlayTest } {
    return {
      eq: equals => new OverlayTest(name, { test: 'eq', equals }, false, undefined),
      exists: () => new OverlayTest(name, { test: 'exists' }, false, undefined),
      match: match => new OverlayTest(name, { test: 'match', match }, false, undefined),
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
/**
 * A document's overlays as the engine reads them: each one's subject kind,
 * and the canonical text of every value each subject holds, by position.
 * `revision` changes whenever a value does.
 */
export type GraphOverlayView = {
  readonly revision: number
  /** The registry's declaration of overlay `name`, none for a shared type or a name it lacks. */
  specOf(name: string): GraphOverlaySpec<unknown> | undefined
  forEachText(name: string, visit: (positions: readonly number[], text: string) => void): Promise<void>
  /** @internal The values as the engine takes them, which `forEachText` would visit; none to visit them. */
  engineValues?(name: string): Promise<NativeOverlayValues | undefined>
}

export type GraphQueryHost = {
  readonly overlays?: GraphOverlayView
  // Overlays naming what the host could not resolve: a walk node such a
  // subject ends in, or whose via names one's end, counts as unresolved,
  // beside the spec's flag.
  readonly unresolvedOverlays?: readonly string[]
}

export type GraphQueryBudget = 'steps' | 'time' | 'memory'

export type GraphQueryFailure =
  | { readonly kind: GraphQueryBudget | 'unanswerable'; readonly message: string }
  | { readonly kind: 'query'; readonly rule: GraphQueryRule; readonly message: string }

// held, built: bytes, as B5 counts them.
export type GraphQueryStats = { readonly ms: number; readonly steps: number; readonly held: number; readonly built: number }

export type GraphListOptions = {
  readonly budget?: number
  readonly timeLimitMs?: number
  readonly memoryLimit?: number
}

/** Lists what an answer names, as JSON, in turn with its engine's runs. */
export type GraphLister = (options: GraphListOptions) => Promise<string>

export type GraphListing<T> = (
  | { readonly ok: true; readonly value: T }
  | { readonly ok: false; readonly error: GraphQueryFailure }
) & { readonly stats: GraphQueryStats }

/** Subjects of one kind; `complemented`, every subject of the kind but those. */
export class GraphSubjectSet {
  readonly #list: GraphLister

  constructor(
    readonly kind: string,
    readonly complemented: boolean,
    list: GraphLister,
  ) {
    this.#list = list
  }

  /** Every subject's path, in the spec's subject order. */
  async paths(options: GraphListOptions = {}): Promise<GraphListing<readonly (readonly number[])[]>> {
    return JSON.parse(await this.#list(options))
  }
}

/** Every node of a derived kind, keyed by how it is derived. */
export class GraphUniverse {
  readonly #list: GraphLister

  constructor(
    readonly key: string,
    readonly kind: number,
    list: GraphLister,
  ) {
    this.#list = list
  }

  async nodes(options: GraphListOptions = {}): Promise<GraphListing<readonly number[]>> {
    return JSON.parse(await this.#list(options))
  }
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

export type GraphRewriteUse = {
  readonly pair: number
  readonly from: number
  readonly to: number
  readonly sources: readonly number[]
}

export type GraphCount = number | bigint

export type GraphPathCount = { readonly source: number; readonly target: number; readonly count: GraphCount }

/** Without `bySource`, one per target over every source. */
export type GraphDepth = { readonly source?: number; readonly target: number; readonly depth: number }

/** A state, then the ids of the places a path may take after it, once per edge it takes there. */
export type GraphPlace = readonly [read: number, node: number, ...next: number[]]

/** Ids number the places of a value's listings in order; a path is a start, then one entry of each place's next, to a place whose node is the target; equal entries are copies, each counted in count. */
export type GraphAllListing = {
  readonly source: number
  readonly target: number
  readonly count: GraphCount
  readonly places: readonly GraphPlace[]
  readonly starts: readonly number[]
}

/** A state of a listed path, then the id of the chain of the path's later states unless it is the last. */
export type GraphChain = readonly [read: number, node: number] | readonly [read: number, node: number, next: number]

/** Ids number the chains of a value's listings in order; a path is the id of its first state's chain, once per copy: per path with equal states whose parallel edges differ. */
export type GraphChained = { readonly chains: readonly GraphChain[]; readonly paths: readonly number[] }

/** Paths in path order. */
export type GraphShortestListing = GraphChained & { readonly source: number; readonly target: number }

/** `dominators` is the chain of the nearest dominator, each chain's next that of its state's immediate dominator; absent when none. Without `bySource`, one per target over every source. */
export type GraphDominators = {
  readonly chains: readonly GraphChain[]
  readonly dominators?: number
  readonly source?: number
  readonly target: number
}

/** Without `bySource`, one listing per package over every source. */
export type GraphWhyListing = GraphChained & {
  readonly package: number
  readonly source?: number
  readonly total?: GraphCount
}

/**
 * Keys by their canonical JSON in code-unit order, then the subjects with no key; zero counts are left out. `subjects`,
 * asked for, in subject order.
 */
export type GraphKeyCount = ({ readonly key: unknown; readonly count: number } | { readonly none: number }) & {
  readonly subjects?: readonly (readonly number[])[]
}

export type GraphVariant = {
  readonly workspace: readonly number[]
  readonly package: number
  readonly dependencies: readonly number[]
}

/** `uses` in subject order. */
export type GraphIntroduced = {
  readonly package: number
  readonly uses: readonly (readonly number[])[]
}

/** States in position order; edges index them, one per list entry; attributions by state, then overlay as given, then subject. */
export type GraphExplanation = {
  readonly package: number
  readonly states: readonly (readonly [source: number, node: number])[]
  readonly edges: readonly (readonly [from: number, to: number])[]
  readonly attributions: readonly GraphStateAttribution[]
}

export type GraphStateAttribution = {
  readonly state: number
  readonly overlay: string
  readonly subject: readonly number[]
  readonly value: unknown
}

/** `unresolved` and `incomplete` as the run's problems, for this item's sources alone. */
export type GraphDropped = {
  readonly source?: number
  readonly nodes: readonly number[]
  readonly packages: readonly number[]
  readonly unresolved: readonly number[]
  readonly incomplete: readonly number[]
}

/** `unresolved` and `incomplete` as the run's problems, for this source alone. */
export type GraphReach = {
  readonly source: number
  readonly reaches: boolean
  readonly unresolved: readonly number[]
  readonly incomplete: readonly number[]
}

/** A read's block: its nodes ascending; edges index them, one per list entry; crossings index another read's block. */
export type GraphBlock = {
  readonly read: number
  readonly nodes: readonly number[]
  readonly edges: readonly (readonly [from: number, to: number])[]
  readonly crossings: readonly (readonly [from: number, into: number, to: number])[]
}

/** A source's graph as its reads, ascending, each listed as a block before it. */
export type GraphSourceReads = { readonly source: number; readonly reads: readonly number[] }

export type GraphItem = GraphBlock | GraphSourceReads

/** A strongly connected component with a cycle: in each of `reads`, the states of `nodes`; or states of several reads, joined by crossings. Ascending. */
export type GraphComponent =
  | { readonly reads: readonly number[]; readonly nodes: readonly number[] }
  | { readonly states: readonly (readonly [read: number, node: number])[] }

export type GraphQueryValue =
  | GraphNodes
  | { readonly sort: 'subjects'; readonly set: GraphSubjectSet }
  | { readonly sort: 'occurrences'; readonly occurrences: GraphOccurrences }
  | { readonly sort: 'rewrites'; readonly rewrites: readonly GraphRewriteUse[] }
  | { readonly sort: 'count'; readonly counts: readonly GraphPathCount[] }
  | { readonly sort: 'depth'; readonly depths: readonly GraphDepth[] }
  | { readonly sort: 'shortest'; readonly listings: readonly GraphShortestListing[] }
  | { readonly sort: 'dominators'; readonly listings: readonly GraphDominators[] }
  | { readonly sort: 'all'; readonly listings: readonly GraphAllListing[] }
  | { readonly sort: 'reaches'; readonly reaches: readonly GraphReach[] }
  | { readonly sort: 'graph'; readonly graphs: readonly GraphItem[] }
  | { readonly sort: 'components'; readonly components: readonly GraphComponent[] }
  | { readonly sort: 'why'; readonly listings: readonly GraphWhyListing[] }
  | { readonly sort: 'dropped'; readonly listings: readonly GraphDropped[] }
  | { readonly sort: 'variants'; readonly listings: readonly GraphVariant[] }
  | { readonly sort: 'countBy'; readonly counts: readonly GraphKeyCount[] }
  | { readonly sort: 'introducedBy'; readonly listings: readonly GraphIntroduced[] }
  | { readonly sort: 'explain'; readonly listings: readonly GraphExplanation[] }

/** The flagged nodes and sources the run read, of which more may exist (`unresolved`) or do (`incomplete`). */
export type GraphQueryProblem = { readonly kind: 'unresolved' | 'incomplete'; readonly nodes: readonly number[] }

export type GraphQueryOutcome =
  | { readonly ok: true; readonly value: GraphQueryValue }
  | { readonly ok: false; readonly error: GraphQueryFailure }

export type GraphQueryResult = GraphQueryOutcome & {
  readonly problems: readonly GraphQueryProblem[]
  readonly stats: GraphQueryStats
}

/** How a stream's run ended, with its caveat and stats. */
export type GraphQueryEnd = (
  | { readonly chunk: 'end'; readonly status: 'ok' }
  | { readonly chunk: 'end'; readonly status: 'error'; readonly error: GraphQueryFailure }
) & { readonly problems: readonly GraphQueryProblem[]; readonly stats: GraphQueryStats }

/**
 * A run of the value's items, in order. `subjects`, `occurrences` and an all-but `nodes` value are one item;
 * any other value's items are its list entries. An empty value is one run.
 */
export type GraphQueryItems = { readonly chunk: 'items'; readonly value: GraphQueryValue }

/** A stream yields runs of items, then exactly one `end`, last, unless it throws; runs before an error `end` or a throw are partial. */
export type GraphQueryChunk = GraphQueryItems | GraphQueryEnd

export type GraphQueryParams = Readonly<Record<string, string | readonly string[]>>

export type GraphRunOptions = GraphListOptions & {
  readonly params?: GraphQueryParams
  readonly limits?: GraphQueryLimits
}

export type GraphStreamOptions = GraphRunOptions & {
  /** The most encoded bytes of items a chunk holds; a chunk holds at least one item, but an empty value is one empty chunk. */
  readonly maxChunkBytes?: number
}

export class GraphQueryPlan {
  constructor(
    readonly node: GraphQueryNode,
    readonly sort: GraphQuerySort,
    readonly params: readonly string[],
  ) {}
}

function rethrown(error: unknown): unknown {
  return engineError(
    error,
    (rule, message) => new GraphRecordError(rule, message),
    (kind, rule, message) =>
      kind === 'query' && rule !== undefined && isGraphQueryRule(rule) ? new GraphQueryError(rule, message) : undefined,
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

// JSON.parse reads every number as a double, so the native build writes a bigint as `{ $bigint }`.
function revived(_: string, value: unknown): unknown {
  if (typeof value === 'object' && value !== null && '$bigint' in value && typeof value.$bigint === 'string') {
    return BigInt(value.$bigint)
  }
  return value
}

function parsed(text: string) {
  return text.includes('"$bigint"') ? JSON.parse(text, revived) : JSON.parse(text)
}

const NUMBERS = new Set(['depth', 'limit', 'k', 'budget', 'timeLimitMs', 'memoryLimit', 'waitedMs', 'maxDepth', 'maxNodes', 'maxParamValues'])

// JSON has no text for a non-finite number; the native build reads String(number).
function written(value: unknown): string {
  return JSON.stringify(value, function (this: unknown, key: string, at: unknown) {
    if (key === 'equals' && isWhere(this) && !isJsonValue(this.equals)) {
      throw new GraphQueryError('value', 'eq takes a JSON value')
    }
    if (isPredicate(this, 'eq') && key === 'value' && !isJsonValue(at)) {
      throw new GraphQueryError('value', 'eq takes a JSON value')
    }
    if (isPredicate(this, 'in') && key === 'values' && !isJsonValue(at)) {
      throw new GraphQueryError('value', 'in takes JSON values')
    }
    const numeric = NUMBERS.has(key) || (key === 'value' && isPredicate(this, 'cmp'))
    return typeof at === 'number' && !Number.isFinite(at) && numeric ? String(at) : at
  })
}

function isWhere(holder: unknown): holder is { readonly op: 'where'; readonly equals?: unknown } {
  return typeof holder === 'object' && holder !== null && 'op' in holder && holder.op === 'where'
}

function isPredicate(holder: unknown, pred: GraphValuePredicate['pred']): boolean {
  return typeof holder === 'object' && holder !== null && 'pred' in holder && holder.pred === pred
}

/** A store a query engine reads, such as a `GraphBuilder`. */
export type GraphQueryStore = {
  readonly spec: GraphSpec
  nativeEngine(hasOverlays: boolean, unresolvedOverlays: string[], unresolvedKinds: Record<string, string>): Promise<NativeEngine>
}

// The unresolved overlays a host names, and the subject kinds of those its registry holds.
function hostKinds(host: GraphQueryHost): { unresolved: string[]; kinds: Record<string, string> } {
  const unresolved = [...(host.unresolvedOverlays ?? [])]
  const kinds: Record<string, string> = {}
  for (const name of unresolved) {
    const kind = host.overlays?.specOf(name)?.subject
    if (kind !== undefined) {
      kinds[name] = kind
    }
  }
  return { unresolved, kinds }
}

export type GraphQueryHeldBytes = {
  readonly records: number
  readonly index: number
  readonly overlays: number
  readonly caches: number
  readonly total: number
}

type Built = { readonly engine: NativeEngine; readonly unresolved: string[]; readonly kinds: Record<string, string> }

// What `built` built, taken by the constructor it calls; set nowhere else.
let handed: Built | undefined

/** Queries over a document of any spec: its subjects, walks and overlays. */
export class GraphQueryEngine {
  private readonly engine: NativeEngine
  readonly defaultMemoryLimit: number
  /** The bytes kept cached between runs unless `setCacheLimit` sets another limit. */
  readonly defaultCacheLimit: number
  private readonly sent = new Map<string, number>()
  private readonly declared = new Set<string>()
  private turn: Promise<unknown> = Promise.resolve()

  /** `document` is the document's JSON text. */
  constructor(
    readonly spec: GraphSpec,
    document: Uint8Array,
    readonly host: GraphQueryHost = {},
  ) {
    const built = handed
    handed = undefined
    const { unresolved, kinds } = built ?? hostKinds(host)
    if (built !== undefined) {
      this.engine = built.engine
    } else {
      this.engine = rethrowingNow(
        () => new (engine().NativeEngine)(spec.native, document, host.overlays !== undefined, unresolved, kinds),
      )
    }
    this.defaultMemoryLimit = this.engine.defaultMemoryLimit()
    this.defaultCacheLimit = this.engine.defaultCacheLimit()
  }

  /**
   * Frees its records, model, caches and overlay values, and the answers of
   * its streams and subject sets, now, or as a run in flight ends. Every
   * later call throws.
   */
  close(): void {
    this.engine.close()
  }

  [Symbol.dispose](): void {
    this.close()
  }

  /** Keeps at most `bytes` of cache entries between runs, from the next run's start or end on. */
  setCacheLimit(bytes: number): void {
    try {
      this.engine.setCacheLimit(bytes)
    } catch (error) {
      throw rethrown(error)
    }
  }

  /**
   * The bytes the engine holds: its records, the per-node tables over them and the numbering it
   * reads positions by, the overlay values sent to it, and its model and other cache entries.
   * What it shares with the store it was built from, with overlays or with other engines counts
   * in each.
   */
  heldBytes(): GraphQueryHeldBytes {
    const { records, index, overlays, caches } = this.engine.heldBytes()
    return { records, index, overlays, caches, total: records + index + overlays + caches }
  }

  /**
   * Queries over the nodes a store holds, answered as over the document it
   * writes, without writing it. Overlay values are sent at the positions the
   * store gives when they are sent, so a store written since needs a new engine.
   */
  static ofStore(store: GraphQueryStore, host: GraphQueryHost = {}): Promise<GraphQueryEngine> {
    return GraphQueryEngine.built(store.spec, host, (unresolved, kinds) =>
      store.nativeEngine(host.overlays !== undefined, unresolved, kinds),
    )
  }

  /** As the constructor builds it, reading `document` off the JS thread; it must not change until this settles. */
  static ofDocument(spec: GraphSpec, document: Uint8Array, host: GraphQueryHost = {}): Promise<GraphQueryEngine> {
    return GraphQueryEngine.built(spec, host, (unresolved, kinds) =>
      engine().engineOf(spec.native, document, host.overlays !== undefined, unresolved, kinds),
    )
  }

  private static async built(
    spec: GraphSpec,
    host: GraphQueryHost,
    build: (unresolved: string[], kinds: Record<string, string>) => Promise<NativeEngine>,
  ): Promise<GraphQueryEngine> {
    const { unresolved, kinds } = hostKinds(host)
    const native = await rethrowing(build(unresolved, kinds))
    handed = { engine: native, unresolved, kinds }
    return new GraphQueryEngine(spec, new Uint8Array(), host)
  }

  private declare(names: Iterable<string>): void {
    const specs = new Map<string, GraphOverlaySpec<unknown>>()
    for (const name of names) {
      const spec = this.host.overlays?.specOf(name)
      if (spec !== undefined && !this.declared.has(name)) {
        specs.set(name, spec)
      }
    }
    if (specs.size > 0) {
      rethrowingNow(() => this.engine.overlayDeclarations(graphDeclarationRecords(this.spec, [...specs])))
      for (const name of specs.keys()) {
        this.declared.add(name)
      }
    }
  }

  /** Decides each node's sort and the params it reads, refusing what cannot run. */
  compile(node: GraphQueryNode | QueryExpr<GraphQuerySort>, limits?: GraphQueryLimits): GraphQueryPlan {
    const at = 'node' in node ? node.node : node
    const text = written(at)
    if (this.host.overlays) {
      this.declare(rethrowingNow(() => this.engine.overlaysIn(text)))
    }
    const { sort, params } = rethrowingNow(() => this.engine.compile(text, limits ? written(limits) : null))
    if ('node' in node && node.sort !== sort) {
      throw new GraphQueryError('sort', `The query is typed ${node.sort} but answers ${sort}`)
    }
    return new GraphQueryPlan(at, sort, params)
  }

  // One call at a time, each timed from when it was asked.
  private inTurn<T>(call: (waitedMs: () => number) => Promise<T>): Promise<T> {
    const asked = performance.now()
    const turn = this.turn.then(() => call(() => performance.now() - asked))
    this.turn = turn.catch(() => undefined)
    return turn
  }

  /** Fails with a result, not a throw, for what the query or the data rule out, unless not even the failure fits the host's largest string. */
  run(plan: GraphQueryPlan, options: GraphRunOptions = {}): Promise<GraphQueryResult> {
    return this.inTurn(async waitedMs => {
      const cursor = await this.started(plan, options, waitedMs)
      return collectGraphQuery(this.chunks(cursor, undefined, call => call()))
    })
  }

  /** The answer in chunks, each read in its own turn, so an unread stream holds back no other call. */
  stream(plan: GraphQueryPlan, options: GraphStreamOptions = {}): AsyncGenerator<GraphQueryChunk, void, undefined> {
    const { maxChunkBytes } = options
    if (maxChunkBytes !== undefined && !(maxChunkBytes >= 0)) {
      throw new RangeError(`A chunk cannot hold ${maxChunkBytes} bytes`)
    }
    return this.streamed(plan, options, maxChunkBytes)
  }

  private async *streamed(
    plan: GraphQueryPlan,
    options: GraphStreamOptions,
    maxChunkBytes: number | undefined,
  ): AsyncGenerator<GraphQueryChunk, void, undefined> {
    const cursor = await this.inTurn(waitedMs => this.started(plan, options, waitedMs))
    yield* this.chunks(cursor, maxChunkBytes, call => this.inTurn(call))
  }

  private async started(plan: GraphQueryPlan, options: GraphRunOptions, waitedMs: () => number): Promise<NativeCursor> {
    const node = written(plan.node)
    await this.sendOverlays(node)
    const sent = {
      params: options.params ?? {},
      budget: options.budget ?? GRAPH_QUERY_BUDGET,
      timeLimitMs: options.timeLimitMs,
      memoryLimit: options.memoryLimit ?? this.defaultMemoryLimit,
      limits: options.limits ?? GRAPH_QUERY_LIMITS,
      waitedMs: waitedMs(),
    }
    return rethrowing(this.engine.start(node, [...plan.params], written(sent)))
  }

  private async *chunks(
    cursor: NativeCursor,
    maxChunkBytes: number | undefined,
    turn: (call: () => Promise<NativeChunk>) => Promise<NativeChunk>,
  ): AsyncGenerator<GraphQueryChunk, void, undefined> {
    let end: GraphQueryEnd | undefined
    try {
      while (end === undefined) {
        const native = await turn(() => rethrowing(cursor.next(maxChunkBytes)))
        const chunk: NativeQueryChunk = parsed(native.json)
        if (chunk.chunk === 'end') {
          end = chunk
        } else {
          yield { chunk: 'items', value: this.valueOf(chunk.value, native) }
        }
      }
    } finally {
      cursor.close()
    }
    yield end
  }

  private lister(list: (sent: NativeListOptions) => Promise<string>): GraphLister {
    return options =>
      this.inTurn(waitedMs =>
        rethrowing(
          list({
            budget: options.budget ?? GRAPH_QUERY_BUDGET,
            waitedMs: waitedMs(),
            ...(options.timeLimitMs === undefined ? {} : { timeLimitMs: options.timeLimitMs }),
            memoryLimit: options.memoryLimit ?? this.defaultMemoryLimit,
          }),
        ),
      )
  }

  // Each lister holds its handle alone, not the run that named it.
  private subjectSet({ kind, complemented, handle }: NativeSubjectSet, chunk: NativeChunk): GraphSubjectSet {
    const found = at(chunk.sets, handle)
    return new GraphSubjectSet(kind, complemented, this.lister(sent => found.paths(sent)))
  }

  private universe({ key, kind, handle }: NativeUniverseRef, chunk: NativeChunk): GraphUniverse {
    const found = at(chunk.universes, handle)
    return new GraphUniverse(key, kind, this.lister(sent => found.nodes(sent)))
  }

  // Sends the values of each overlay a run may read, once per revision.
  private async sendOverlays(node: string): Promise<void> {
    const { overlays, unresolvedOverlays = [] } = this.host
    if (!overlays) {
      return
    }
    const names = new Set([...unresolvedOverlays, ...rethrowingNow(() => this.engine.overlaysIn(node))])
    this.declare(names)
    const { revision } = overlays
    for (const name of names) {
      if (this.sent.get(name) === revision) {
        continue
      }
      const read = await overlays.engineValues?.(name)
      if (read) {
        rethrowingNow(() => this.engine.overlayValuesOf(name, read))
        this.sent.set(name, revision)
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
      await rethrowing(this.engine.overlayValues(name, Uint32Array.from(starts), Int32Array.from(paths), texts))
      this.sent.set(name, revision)
    }
    rethrowingNow(() => this.engine.overlayRevision(revision))
  }

  private valueOf(value: NativeQueryValue, chunk: NativeChunk): GraphQueryValue {
    switch (value.sort) {
      case 'nodes': {
        const { universe, ...rest } = value
        return universe ? { ...rest, universe: this.universe(universe, chunk) } : rest
      }
      case 'subjects':
        return { sort: 'subjects', set: this.subjectSet(value.set, chunk) }
      case 'occurrences': {
        const { occurrences } = value
        return {
          sort: 'occurrences',
          occurrences: {
            ...occurrences,
            reached: this.subjectSet(occurrences.reached, chunk),
            crossed: this.subjectSet(occurrences.crossed, chunk),
          },
        }
      }
      default:
        return value
    }
  }
}

function at<T>(handles: readonly T[], index: number): T {
  const found = handles[index]
  if (found === undefined) {
    throw new Error(`The native answer names handle ${index} of ${handles.length}`)
  }
  return found
}

/** A stream's chunks as one result: its runs joined, or its failure alone. */
export async function collectGraphQuery(chunks: AsyncIterable<GraphQueryChunk>): Promise<GraphQueryResult> {
  const runs: GraphQueryValue[] = []
  for await (const chunk of chunks) {
    if (chunk.chunk === 'items') {
      runs.push(chunk.value)
      continue
    }
    const { problems, stats } = chunk
    return chunk.status === 'ok'
      ? { ok: true, value: joined(runs), problems, stats }
      : { ok: false, error: chunk.error, problems, stats }
  }
  throw new Error('The query stream ended without its end chunk')
}

type SortedValue<S extends GraphQueryValue['sort']> = Extract<GraphQueryValue, { readonly sort: S }>

function isSorted<S extends GraphQueryValue['sort']>(value: GraphQueryValue, sort: S): value is SortedValue<S> {
  return value.sort === sort
}

function entries<S extends GraphQueryValue['sort'], T>(
  runs: readonly GraphQueryValue[],
  sort: S,
  list: (run: SortedValue<S>) => readonly T[],
): T[] {
  return runs.flatMap(run => {
    if (!isSorted(run, sort)) {
      throw new Error(`A stream of ${sort} yields ${run.sort}`)
    }
    return list(run)
  })
}

function joined(runs: readonly GraphQueryValue[]): GraphQueryValue {
  const [first] = runs
  if (first === undefined) {
    throw new Error('An ok stream yields its value')
  }
  if (runs.length === 1) {
    return first
  }
  switch (first.sort) {
    case 'nodes':
      if (first.complemented || first.universe) {
        throw new Error('An all-but answer is one item')
      }
      return { ...first, nodes: entries(runs, 'nodes', run => run.nodes) }
    case 'subjects':
    case 'occurrences':
      throw new Error(`A ${first.sort} answer is one item`)
    case 'rewrites':
      return { sort: 'rewrites', rewrites: entries(runs, 'rewrites', run => run.rewrites) }
    case 'count':
      return { sort: 'count', counts: entries(runs, 'count', run => run.counts) }
    case 'depth':
      return { sort: 'depth', depths: entries(runs, 'depth', run => run.depths) }
    case 'shortest':
      return { sort: 'shortest', listings: entries(runs, 'shortest', run => run.listings) }
    case 'dominators':
      return { sort: 'dominators', listings: entries(runs, 'dominators', run => run.listings) }
    case 'all':
      return { sort: 'all', listings: entries(runs, 'all', run => run.listings) }
    case 'reaches':
      return { sort: 'reaches', reaches: entries(runs, 'reaches', run => run.reaches) }
    case 'graph':
      return { sort: 'graph', graphs: entries(runs, 'graph', run => run.graphs) }
    case 'components':
      return { sort: 'components', components: entries(runs, 'components', run => run.components) }
    case 'why':
      return { sort: 'why', listings: entries(runs, 'why', run => run.listings) }
    case 'dropped':
      return { sort: 'dropped', listings: entries(runs, 'dropped', run => run.listings) }
    case 'variants':
      return { sort: 'variants', listings: entries(runs, 'variants', run => run.listings) }
    case 'countBy':
      return { sort: 'countBy', counts: entries(runs, 'countBy', run => run.counts) }
    case 'introducedBy':
      return { sort: 'introducedBy', listings: entries(runs, 'introducedBy', run => run.listings) }
    case 'explain':
      return { sort: 'explain', listings: entries(runs, 'explain', run => run.listings) }
  }
}
