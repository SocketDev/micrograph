import { readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

import { RICH_SBOM_SPEC, isObject } from '../format/document.js'
import { RICH_SBOM_OVERLAYS, defineGraphOverlayRegistry } from '../overlay/overlay-registry.js'
import { GraphQueryEngine, GraphQueryError } from '../query/graph-query.js'
import { ATLAS } from './test-atlas-docs.js'
import { richSpecWithout } from './test-domain.js'
import { GENERATED_REGISTRY } from './test-generated-values.js'
import { NATIVE, listedNodes } from './test-query.js'
import { corpusCount } from './test-query-reference.js'
import { unwrapped } from './test-utils.js'
import { canonicalJson } from '../util/canonical-json.js'

import type { GraphSpec, GraphValueType } from '../graph/graph-spec.js'
import type { GraphOverlayRegistry } from '../overlay/overlay-registry.js'
import type {
  GraphCrossingEntry,
  GraphOverlayView,
  GraphQueryArg,
  GraphQueryLimits,
  GraphQueryNode,
  GraphQueryResult,
  GraphQueryValue,
  GraphRunOptions,
} from '../query/graph-query.js'

/** `MICROGRAPH_CORPUS` reads another corpus, such as a larger one the generator wrote. */
const CORPUS_DIR =
  process.env['MICROGRAPH_CORPUS'] ?? fileURLToPath(new URL('../../corpus/', import.meta.url))

export type CorpusFrom = 'docs' | 'reference' | 'construction' | 'snapshot'

export const CORPUS_SPECS: Readonly<Record<string, () => GraphSpec>> = {
  'rich-sbom': () => RICH_SBOM_SPEC,
  'rich-sbom-without-uses': () => richSpecWithout('uses'),
  'rich-sbom-without-unreached': () => richSpecWithout('unreached'),
  'rich-sbom-without-workspace': () => richSpecWithout('workspace'),
  'rich-sbom-without-reads': () => richSpecWithout('reads'),
  atlas: () => ATLAS,
}

function isJsonObject(value: unknown): value is { readonly [name: string]: unknown } {
  return isObject(value)
}

const ADVISORY: GraphValueType = {
  type: 'object',
  properties: new Map<string, GraphValueType>([
    ['id', { type: 'string' }],
    ['summary', { type: 'string' }],
    ['aliases', { type: 'list', items: { type: 'string' } }],
  ]),
  required: ['id', 'summary'],
}

const EXAMPLE_REGISTRY = defineGraphOverlayRegistry({
  ...RICH_SBOM_OVERLAYS,
  'example.optional': {
    subject: 'use',
    repeatable: false,
    value: { type: 'true' },
    isValue: (value: unknown): value is true => value === true,
  },
  'example.advisory': { body: true, value: ADVISORY, isValue: isJsonObject },
  'example.affects': {
    subject: 'package',
    repeatable: true,
    value: { type: 'shared', name: 'example.advisory', value: ADVISORY },
    isValue: isJsonObject,
  },
})

const TAGS: GraphValueType = { type: 'list', items: { type: 'string' } }

const CHUNKS_REGISTRY = defineGraphOverlayRegistry({
  ...RICH_SBOM_OVERLAYS,
  'chunks.tags': {
    subject: 'producerPackage',
    repeatable: false,
    value: {
      type: 'object',
      properties: new Map<string, GraphValueType>([
        ['a/b~c', { type: 'list', items: { type: 'natural' } }],
        ['byName', { type: 'map', values: TAGS }],
      ]),
      required: [],
    },
    isValue: isJsonObject,
  },
  'chunks.items': {
    subject: 'use',
    repeatable: true,
    value: { type: 'object', properties: new Map([['tags', TAGS]]), required: [] },
    isValue: isJsonObject,
  },
})

export type CorpusRegistryName = 'rich-sbom' | 'test' | 'example' | 'chunks'

export const CORPUS_REGISTRIES: Readonly<Record<CorpusRegistryName, GraphOverlayRegistry<Record<string, unknown>>>> = {
  'rich-sbom': defineGraphOverlayRegistry(RICH_SBOM_OVERLAYS),
  test: GENERATED_REGISTRY,
  example: EXAMPLE_REGISTRY,
  chunks: CHUNKS_REGISTRY,
}

export function isCorpusRegistryName(name: unknown): name is CorpusRegistryName {
  return typeof name === 'string' && name in CORPUS_REGISTRIES
}

export function readCorpus(path: string): string {
  return readFileSync(join(CORPUS_DIR, path), 'utf8')
}

export function corpusFiles(directory: string): string[] {
  return readdirSync(join(CORPUS_DIR, directory)).sort()
}

export function corpusLines(path: string): unknown[] {
  return readCorpus(path)
    .split('\n')
    .filter(line => line.length > 0)
    .map(line => JSON.parse(line))
}

export function documentLines(doc: readonly unknown[]): string {
  return `[\n${doc.map(record => `  ${canonicalJson(record)}`).join(',\n')}\n]\n`
}

export function compactDocument(text: string): string {
  const lines = text.trim().split('\n')
  return `[${lines
    .slice(1, -1)
    .map(line => line.trim().replace(/,$/, ''))
    .join(',')}]`
}

export function field(value: unknown, name: string): unknown {
  return isObject(value) ? value[name] : undefined
}

export function text(value: unknown, name: string): string {
  const found = field(value, name)
  if (typeof found !== 'string') {
    throw new Error(`No string ${name} in ${JSON.stringify(value)}`)
  }
  return found
}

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

export function texts(value: unknown): string[] {
  if (!Array.isArray(value) || !value.every(item => typeof item === 'string')) {
    throw new Error(`Not a list of strings: ${JSON.stringify(value)}`)
  }
  return value
}

export function positions(value: unknown): number[] {
  if (!Array.isArray(value) || !value.every(item => typeof item === 'number')) {
    throw new Error(`Not a list of positions: ${JSON.stringify(value)}`)
  }
  return value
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
  switch (op) {
    case 'nodes': {
      const match = field(value, 'match')
      return {
        op,
        kind: text(value, 'kind'),
        ...(kindField === undefined ? {} : { field: kindField }),
        ...(match === undefined ? {} : { match: arg(match) }),
        ...(field(value, 'exact') === true ? { exact: true } : {}),
      }
    }
    case 'follow':
      return { op, input: input(), slot: text(value, 'slot') }
    case 'listers':
      return { op, input: input(), slot: text(value, 'slot'), kind: text(value, 'kind') }
    case 'subjects':
      return { op, kind: text(value, 'kind') }
    case 'up':
    case 'under':
      return { op, input: input(), kind: text(value, 'kind') }
    case 'ends':
    case 'count':
    case 'all':
    case 'reaches':
    case 'graph':
    case 'sources':
      return { op, input: input() }
    case 'where': {
      const test = text(value, 'test')
      if (test !== 'eq' && test !== 'exists') {
        throw new Error(`No test ${test}`)
      }
      return {
        op,
        input: input(),
        overlay: text(value, 'overlay'),
        test,
        ...(isObject(value) && 'equals' in value ? { equals: value['equals'] } : {}),
        negate: flag(value, 'negate'),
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
    case 'paths':
      return {
        op,
        walk: text(value, 'walk'),
        ...optionalCross,
        sources: parsedQuery(field(value, 'sources')),
        targets: parsedQuery(field(value, 'targets')),
      }
    case 'introducedBy':
      return { op, packages: parsedQuery(field(value, 'packages')), ...optionalCross }
    case 'variants':
      return { op, ...(workspaces === undefined ? {} : { workspaces }) }
    case 'dependents':
      return {
        op,
        packages: parsedQuery(field(value, 'packages')),
        ...optionalDepth,
        ...optionalCross,
      }
    case 'why':
      return {
        op,
        packages: parsedQuery(field(value, 'packages')),
        k: count(value, 'k'),
        ...optionalSources,
        ...optionalCross,
        total: flag(value, 'total'),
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

type CorpusHostOverlay = {
  readonly kind: string
  readonly values: readonly (readonly [path: readonly number[], text: string])[]
}

export function corpusHostOverlays(value: unknown): Map<string, CorpusHostOverlay> {
  if (!isObject(value)) {
    throw new Error('A host file is an object')
  }
  return new Map(
    Object.entries(value).map(([name, overlay]) => {
      const values = field(overlay, 'values')
      if (!Array.isArray(values)) {
        throw new Error(`Overlay ${name} has no values`)
      }
      return [
        name,
        {
          kind: text(overlay, 'kind'),
          values: values.map(pair => {
            if (!Array.isArray(pair) || typeof pair[1] !== 'string') {
              throw new Error(`Overlay ${name} has a value that is no [path, text]`)
            }
            return [positions(pair[0]), pair[1]] as const
          }),
        },
      ]
    }),
  )
}

function overlayView(overlays: ReadonlyMap<string, CorpusHostOverlay>): GraphOverlayView {
  return {
    revision: 1,
    subjectOf: name => overlays.get(name)?.kind,
    forEachText: async (name, visit) => {
      for (const [path, value] of overlays.get(name)?.values ?? []) {
        visit(path, value)
      }
    },
  }
}

type CorpusRunOptions = Pick<GraphRunOptions, 'budget' | 'timeLimitMs' | 'memoryLimit' | 'limits'>

export function corpusRunOptions(value: unknown): CorpusRunOptions {
  const budget = optionalCount(value, 'budget')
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

/** A run's result as the corpus states it: no stats, no messages, every set listed. */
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
  let engine: GraphQueryEngine
  try {
    engine = new GraphQueryEngine(NATIVE, spec, document, {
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
  return corpusResult(await engine.run(plan, { ...options, params }))
}
