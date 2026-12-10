import { createRequire } from 'node:module'
import { resolve } from 'node:path'

import type { GraphComponents, GraphQueryBudget } from './graph-query-model.js'
import type { Adjacency } from '../util/sharing.js'

/** The addon version this build calls; `native/Cargo.toml` carries the same. */
export const GRAPH_QUERY_NATIVE_VERSION = '0.1.0'

/** A walk model's arrays; `contexts` lists each context's `from, to` pairs. */
export type GraphQueryNativeArrays = {
  readonly step: Adjacency
  readonly reverseStep: Adjacency
  readonly rootListers: Adjacency
  readonly identityOf: Int32Array
  readonly identityRoots: Adjacency
  readonly identityContext: Int32Array
  readonly full: GraphComponents
  readonly cut: GraphComponents
  readonly isFrom: Uint8Array
  readonly frontiers: Adjacency
  readonly frontierMany: Uint8Array
  readonly contexts: Adjacency
  readonly replacingTo: Adjacency
}

export type GraphQueryNativeHits = {
  readonly over?: Exclude<GraphQueryBudget, 'memory'> | null
  readonly steps: number
  readonly identities: Int32Array
  readonly start: Int32Array
  readonly targets: Int32Array
}

export interface GraphQueryNativeModel {
  hits(
    targets: Int32Array,
    stepsLeft: number,
    msLeft: number,
    stepsToClock: number,
  ): Promise<GraphQueryNativeHits>
}

export interface GraphQueryNative {
  version(): string
  NativeModel: new (arrays: GraphQueryNativeArrays) => GraphQueryNativeModel
}

function isGraphQueryNative(value: unknown): value is GraphQueryNative {
  return (
    typeof value === 'object' &&
    value !== null &&
    'version' in value &&
    typeof value.version === 'function' &&
    'NativeModel' in value &&
    typeof value.NativeModel === 'function'
  )
}

export function loadGraphQueryNative(path: string): GraphQueryNative {
  const loaded: unknown = createRequire(import.meta.url)(resolve(path))
  if (!isGraphQueryNative(loaded)) {
    throw new Error(`${path} is not a graph query addon`)
  }
  const version = loaded.version()
  if (version !== GRAPH_QUERY_NATIVE_VERSION) {
    throw new Error(
      `${path} is version ${version}, not ${GRAPH_QUERY_NATIVE_VERSION}`,
    )
  }
  return loaded
}
