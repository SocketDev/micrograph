import { isObject } from '../../src/format/document.js'
import { GraphQueryEngine, GraphQueryError, collectGraphQuery } from '../../src/query/graph-query.js'
import { canonicalJson } from '../../src/util/canonical-json.js'
import { graphScopedSpec } from '../../src/overlay/overlay-registry.js'
import { CORPUS_REGISTRIES, field, text, texts } from './test-corpus.js'
import { NATIVE, listedNodes } from './test-query.js'
import { corpusCount } from './test-query-reference.js'
import { unwrapped } from './test-utils.js'

import type { GraphSpec } from '../../src/graph/graph-spec.js'
import type { GraphOverlaySpec } from '../../src/overlay/overlay-registry.js'
import type {
  GraphCrossingEntry,
  GraphOverlayView,
  GraphQueryArg,
  GraphQueryHost,
  GraphQueryLimits,
  GraphQueryNode,
  GraphQueryResult,
  GraphQueryValue,
  GraphStreamOptions,
  GraphValueOrder,
  GraphValuePredicate,
} from '../../src/query/graph-query.js'
import type { CorpusHostOverlay } from './test-corpus.js'

function optionalText(value: unknown, name: string): string | undefined {
  const found = field(value, name)
  return found === undefined ? undefined : text(value, name)
}

function count(value: unknown, name: string): number {
  const found = field(value, name)
  if (typeof found !== 'number') {
    throw new Error(`No number ${name} in ${JSON.stringify(value)}`)
  }
  return found
}

function optionalCount(value: unknown, name: string): number | undefined {
  return field(value, name) === undefined ? undefined : count(value, name)
}

function flag(value: unknown, name: string): boolean {
  const found = field(value, name)
  if (typeof found !== 'boolean') {
    throw new Error(`No boolean ${name} in ${JSON.stringify(value)}`)
  }
  return found
}

function entry(value: unknown, name: string): GraphCrossingEntry | undefined {
  const found = field(value, name)
  if (found === undefined || found === 'all' || found === 'matching') {
    return found
  }
  throw new Error(`No entry rule ${JSON.stringify(found)}`)
}

function arg(value: unknown): GraphQueryArg {
  const kind = text(value, 'arg')
  if (kind === 'literal') {
    return { arg: 'literal', value: text(value, 'value') }
  }
  if (kind === 'param') {
    return { arg: 'param', name: text(value, 'name') }
  }
  throw new Error(`No arg ${kind}`)
}

function order(value: unknown): GraphValueOrder {
  const found = text(value, 'op')
  if (found === '<' || found === '<=' || found === '>' || found === '>=') {
    return found
  }
  throw new Error(`No order ${found}`)
}

function list(value: unknown, name: string): readonly unknown[] {
  const found = field(value, name)
  if (!Array.isArray(found)) {
    throw new Error(`No list ${name} in ${JSON.stringify(value)}`)
  }
  return found
}

function predicate(value: unknown): GraphValuePredicate {
  const pred = text(value, 'pred')
  switch (pred) {
    case 'eq':
      return { pred, value: field(value, 'value') }
    case 'in':
      return { pred, values: list(value, 'values') }
    case 'cmp':
      return { pred, op: order(value), value: count(value, 'value') }
    case 'glob':
      return { pred, match: arg(field(value, 'match')) }
    case 'field':
      return { pred, name: text(value, 'name'), test: predicate(field(value, 'test')) }
    case 'any':
    case 'not':
      return { pred, test: predicate(field(value, 'test')) }
    case 'and':
    case 'or':
      return { pred, tests: list(value, 'tests').map(predicate) }
    case 'exists':
      return { pred }
    default:
      throw new Error(`No predicate ${pred}`)
  }
}

function operation(value: unknown): 'union' | 'intersect' | 'except' {
  const found = text(value, 'operation')
  if (found === 'union' || found === 'intersect' || found === 'except') {
    return found
  }
  throw new Error(`No set operation ${found}`)
}

export function corpusQuery(value: unknown): GraphQueryNode {
  const node = parsedQuery(value)
  if (canonicalJson(node) !== canonicalJson(value)) {
    throw new Error(`The corpus runner does not read all of ${JSON.stringify(value)}`)
  }
  return node
}

function parsedQuery(value: unknown): GraphQueryNode {
  const input = () => parsedQuery(field(value, 'input'))
  const op = text(value, 'op')
  const kindField = optionalText(value, 'field')
  const depth = optionalCount(value, 'depth')
  const cross = entry(value, 'cross')
  const optionalDepth = depth === undefined ? {} : { depth }
  const optionalCross = cross === undefined ? {} : { cross }
  const child = (name: string): GraphQueryNode | undefined =>
    field(value, name) === undefined ? undefined : parsedQuery(field(value, name))
  const sources = child('sources')
  const workspaces = child('workspaces')
  const optionalSources = sources === undefined ? {} : { sources }
  const within = child('within')
  const optionalWithin = within === undefined ? {} : { within }
  const match = field(value, 'match')
  const matched = () => ({
    ...(kindField === undefined ? {} : { field: kindField }),
    ...(match === undefined ? {} : { match: arg(match) }),
  })
  switch (op) {
    case 'nodes':
      return {
        op,
        kind: text(value, 'kind'),
        ...matched(),
        ...(field(value, 'exact') === true ? { exact: true } : {}),
      }
    case 'follow':
      return { op, input: input(), slot: text(value, 'slot') }
    case 'listers':
      return { op, input: input(), slot: text(value, 'slot'), kind: text(value, 'kind') }
    case 'subjects':
      return { op, kind: text(value, 'kind'), ...matched() }
    case 'up':
    case 'under':
      return { op, input: input(), kind: text(value, 'kind') }
    case 'at':
      return { op, input: input(), nodes: parsedQuery(field(value, 'nodes')) }
    case 'ends':
    case 'direct':
    case 'count':
    case 'all':
    case 'reaches':
    case 'graph':
    case 'components':
    case 'sources':
      return { op, input: input() }
    case 'where': {
      const test = text(value, 'test')
      if (test !== 'eq' && test !== 'exists' && test !== 'match') {
        throw new Error(`No test ${test}`)
      }
      return {
        op,
        input: input(),
        overlay: text(value, 'overlay'),
        test,
        ...(isObject(value) && 'equals' in value ? { equals: value['equals'] } : {}),
        ...(match === undefined ? {} : { match: predicate(match) }),
        ...(isObject(value) && 'via' in value ? { via: text(value, 'via') } : {}),
        negate: flag(value, 'negate'),
      }
    }
    case 'countBy': {
      const by = isObject(value) ? value['by'] : undefined
      if (by !== undefined && !(Array.isArray(by) && by.every(name => typeof name === 'string'))) {
        throw new Error('countBy takes by as names')
      }
      return {
        op,
        input: input(),
        overlay: text(value, 'overlay'),
        ...(by === undefined ? {} : { by }),
        ...(isObject(value) && 'via' in value ? { via: text(value, 'via') } : {}),
        ...(field(value, 'subjects') === undefined ? {} : { subjects: flag(value, 'subjects') }),
      }
    }
    case 'set':
      return {
        op,
        operation: operation(value),
        left: parsedQuery(field(value, 'left')),
        right: parsedQuery(field(value, 'right')),
      }
    case 'let':
      return {
        op,
        name: text(value, 'name'),
        value: parsedQuery(field(value, 'value')),
        body: parsedQuery(field(value, 'body')),
      }
    case 'ref':
      return { op, name: text(value, 'name') }
    case 'steps':
    case 'reverseSteps':
      return { op, walk: text(value, 'walk'), input: input(), ...optionalDepth }
    case 'shortest':
      return { op, input: input(), k: count(value, 'k') }
    case 'dominators':
      return { op, input: input(), bySource: flag(value, 'bySource') }
    case 'paths':
      return {
        op,
        walk: text(value, 'walk'),
        ...optionalCross,
        sources: parsedQuery(field(value, 'sources')),
        targets: parsedQuery(field(value, 'targets')),
        ...optionalWithin,
      }
    case 'introducedBy':
      return {
        op,
        packages: parsedQuery(field(value, 'packages')),
        ...optionalCross,
        ...(field(value, 'byPackage') === undefined ? {} : { byPackage: flag(value, 'byPackage') }),
      }
    case 'variants':
      return { op, ...(workspaces === undefined ? {} : { workspaces }) }
    case 'dependents':
    case 'dependencies':
      return {
        op,
        packages: parsedQuery(field(value, 'packages')),
        ...optionalDepth,
        ...optionalCross,
        ...optionalWithin,
      }
    case 'depth':
      return { op, input: input(), bySource: flag(value, 'bySource') }
    case 'why':
      return {
        op,
        packages: parsedQuery(field(value, 'packages')),
        k: count(value, 'k'),
        ...optionalSources,
        ...optionalCross,
        ...optionalWithin,
        total: flag(value, 'total'),
        bySource: flag(value, 'bySource'),
      }
    case 'dropped':
      return {
        op,
        packages: parsedQuery(field(value, 'packages')),
        ...optionalSources,
        ...optionalCross,
        bySource: flag(value, 'bySource'),
      }
    case 'explain':
      return {
        op,
        packages: parsedQuery(field(value, 'packages')),
        overlays: texts(field(value, 'overlays')),
        ...optionalSources,
        ...optionalCross,
      }
    default:
      throw new Error(`The corpus has no op ${op}`)
  }
}

// The query registry declares each overlay a host file holds, of the kind it names.
function corpusSpecOf(overlays: ReadonlyMap<string, CorpusHostOverlay>, name: string): GraphOverlaySpec<unknown> | undefined {
  const held = overlays.get(name)
  if (!held) {
    return undefined
  }
  const spec = graphScopedSpec(CORPUS_REGISTRIES.query, name)
  if (spec.subject !== held.kind) {
    throw new Error(`Host overlay ${name} is of ${held.kind}, not ${spec.subject}`)
  }
  return spec
}

function overlayView(overlays: ReadonlyMap<string, CorpusHostOverlay>): GraphOverlayView {
  return {
    revision: 1,
    specOf: name => corpusSpecOf(overlays, name),
    forEachText: async (name, visit) => {
      for (const [path, value] of overlays.get(name)?.values ?? []) {
        visit(path, value)
      }
    },
  }
}

type CorpusRunOptions = Pick<GraphStreamOptions, 'budget' | 'timeLimitMs' | 'memoryLimit' | 'limits' | 'maxChunkBytes'>

export function corpusRunOptions(value: unknown): CorpusRunOptions {
  const budget = optionalCount(value, 'budget')
  const maxChunkBytes = optionalCount(value, 'maxChunkBytes')
  const limits = field(value, 'limits')
  const read: GraphQueryLimits | undefined =
    limits === undefined
      ? undefined
      : {
          maxDepth: count(limits, 'maxDepth'),
          maxNodes: count(limits, 'maxNodes'),
          maxParamValues: count(limits, 'maxParamValues'),
        }
  return {
    budget: budget ?? Infinity,
    timeLimitMs: Infinity,
    memoryLimit: Infinity,
    ...(read === undefined ? {} : { limits: read }),
    ...(maxChunkBytes === undefined ? {} : { maxChunkBytes }),
  }
}

export function corpusParams(value: unknown): Record<string, string | string[]> {
  if (value === undefined) {
    return {}
  }
  if (!isObject(value)) {
    throw new Error('Params are an object')
  }
  return Object.fromEntries(
    Object.entries(value).map(([name, given]) => [name, typeof given === 'string' ? given : texts(given)]),
  )
}

async function corpusValue(value: GraphQueryValue): Promise<unknown> {
  switch (value.sort) {
    case 'nodes':
      return { sort: 'nodes', nodes: await listedNodes(value) }
    case 'subjects':
      return { sort: 'subjects', kind: value.set.kind, subjects: unwrapped(await value.set.paths()) }
    case 'count':
      return { sort: 'count', counts: value.counts.map(each => ({ ...each, count: corpusCount(each.count) })) }
    case 'why':
      return {
        sort: 'why',
        listings: value.listings.map(({ total, ...listing }) => ({
          ...listing,
          ...(total === undefined ? {} : { total: corpusCount(total) }),
        })),
      }
    case 'occurrences':
    case 'rewrites':
      throw new Error(`The corpus has no ${value.sort} answers`)
    default:
      return value
  }
}

async function corpusResult(result: GraphQueryResult): Promise<unknown> {
  const { problems } = result
  if (!result.ok) {
    const { kind } = result.error
    return {
      ok: false,
      error: { kind, ...(result.error.kind === 'query' ? { rule: result.error.rule } : {}) },
      problems,
    }
  }
  return { ok: true, value: await corpusValue(result.value), problems }
}

export async function wrapperAnswer(
  spec: GraphSpec,
  document: Uint8Array,
  overlays: ReadonlyMap<string, CorpusHostOverlay> | undefined,
  unresolvedOverlays: readonly string[],
  query: GraphQueryNode,
  params: Readonly<Record<string, string | readonly string[]>>,
  options: CorpusRunOptions,
): Promise<unknown> {
  return engineAnswer(host => new GraphQueryEngine(spec, document, host), overlays, unresolvedOverlays, query, params, options)
}

/** As `wrapperAnswer`, over the engine `build` makes for the corpus host. */
export async function engineAnswer(
  build: (host: GraphQueryHost) => GraphQueryEngine | Promise<GraphQueryEngine>,
  overlays: ReadonlyMap<string, CorpusHostOverlay> | undefined,
  unresolvedOverlays: readonly string[],
  query: GraphQueryNode,
  params: Readonly<Record<string, string | readonly string[]>>,
  options: CorpusRunOptions,
): Promise<unknown> {
  let engine: GraphQueryEngine
  try {
    engine = await build({
      ...(overlays === undefined ? {} : { overlays: overlayView(overlays) }),
      unresolvedOverlays,
    })
  } catch (error) {
    if (error instanceof GraphQueryError) {
      return { refusedAtBuild: error.rule }
    }
    throw error
  }
  let plan: ReturnType<GraphQueryEngine['compile']>
  try {
    plan = engine.compile(query, options.limits)
  } catch (error) {
    if (error instanceof GraphQueryError) {
      return { refused: error.rule }
    }
    throw error
  }
  const { maxChunkBytes, ...run } = options
  return corpusResult(
    maxChunkBytes === undefined
      ? await engine.run(plan, { ...run, params })
      : await collectGraphQuery(engine.stream(plan, { ...run, params, maxChunkBytes })),
  )
}
