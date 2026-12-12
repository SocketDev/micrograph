import { fileURLToPath } from 'node:url'

import { loadGraphQueryNative } from '../query/graph-query-native.js'

import type { GraphQueryNative } from '../query/graph-query-native.js'

let loaded: GraphQueryNative | undefined

/** The Rust engine that ships with this package. */
export function engine(): GraphQueryNative {
  loaded ??= loadGraphQueryNative(fileURLToPath(new URL('../../target/micrograph-native.node', import.meta.url)))
  return loaded
}
