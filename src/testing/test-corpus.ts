import { readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

import { MICRO_SBOM_SPEC, isObject } from '../format/document.js'
import { MICRO_SBOM_OVERLAYS, defineGraphOverlayRegistry } from '../overlay/overlay-registry.js'
import { ATLAS, ATLAS_HOPS, ATLAS_REACH } from './test-atlas-docs.js'
import { microSBOMSpecReadingDirect, microSBOMSpecWithout } from './test-domain.js'
import { GENERATED_REGISTRY } from './test-generated-values.js'
import { canonicalJson } from '../util/canonical-json.js'

import type { GraphSpec, GraphValueType } from '../graph/graph-spec.js'
import type { GraphOverlayRegistry } from '../overlay/overlay-registry.js'

/** `MICROGRAPH_CORPUS` reads another corpus, such as a larger one the generator wrote. */
const CORPUS_DIR =
  process.env['MICROGRAPH_CORPUS'] ?? fileURLToPath(new URL('../../corpus/', import.meta.url))

export type CorpusFrom = 'docs' | 'reference' | 'construction' | 'snapshot'

export const CORPUS_SPECS: Readonly<Record<string, () => GraphSpec>> = {
  'micro-sbom': () => MICRO_SBOM_SPEC,
  'micro-sbom-without-uses': () => microSBOMSpecWithout('uses'),
  'micro-sbom-without-unreached': () => microSBOMSpecWithout('unreached'),
  'micro-sbom-without-workspace': () => microSBOMSpecWithout('workspace'),
  'micro-sbom-without-reads': () => microSBOMSpecWithout('reads'),
  'micro-sbom-reading-direct': microSBOMSpecReadingDirect,
  atlas: () => ATLAS,
  'atlas-reach': () => ATLAS_REACH,
  'atlas-with-hops': () => ATLAS_HOPS,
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

const HASH: GraphValueType = {
  type: 'object',
  properties: new Map<string, GraphValueType>([
    ['alg', { type: 'string' }],
    [
      'content',
      {
        type: 'union',
        alternatives: new Map<string, GraphValueType>([
          ['hex', { type: 'hex' }],
          ['text', { type: 'string' }],
        ]),
      },
    ],
  ]),
  required: ['alg', 'content'],
}

const EXAMPLE_REGISTRY = defineGraphOverlayRegistry({
  ...MICRO_SBOM_OVERLAYS,
  'example.optional': {
    subject: 'use',
    repeatable: false,
    value: { type: 'true' },
    isValue: (value: unknown): value is true => value === true,
  },
  'example.advisory': { shared: true, value: ADVISORY, isValue: isJsonObject },
  'example.affects': {
    subject: 'package',
    repeatable: true,
    value: { type: 'shared', name: 'example.advisory', value: ADVISORY },
    isValue: isJsonObject,
  },
  'example.hash': {
    subject: 'package',
    repeatable: false,
    value: HASH,
    isValue: isJsonObject,
  },
})

const TAGS: GraphValueType = { type: 'list', items: { type: 'string' } }

const CHUNKS_REGISTRY = defineGraphOverlayRegistry({
  ...MICRO_SBOM_OVERLAYS,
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

export type CorpusRegistryName = 'micro-sbom' | 'test' | 'example' | 'chunks'

export const CORPUS_REGISTRIES: Readonly<Record<CorpusRegistryName, GraphOverlayRegistry<Record<string, unknown>>>> = {
  'micro-sbom': defineGraphOverlayRegistry(MICRO_SBOM_OVERLAYS),
  test: GENERATED_REGISTRY,
  example: EXAMPLE_REGISTRY,
  chunks: CHUNKS_REGISTRY,
}

export function isCorpusRegistryName(name: unknown): name is CorpusRegistryName {
  return typeof name === 'string' && Object.hasOwn(CORPUS_REGISTRIES, name)
}

export function readCorpus(path: string): string {
  return readFileSync(join(CORPUS_DIR, path), 'utf8')
}

export function corpusFiles(directory: string, extension: '.json' | '.jsonl'): string[] {
  return readdirSync(join(CORPUS_DIR, directory))
    .filter(name => name.endsWith(extension))
    .sort()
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

export type CorpusHostOverlay = {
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
