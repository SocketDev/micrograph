import { fileURLToPath } from 'node:url'

import { loadGraphQueryNative } from '../query/graph-query-native.js'

import type { GraphQueryNative } from '../query/graph-query-native.js'

let path: string | undefined
let loaded: GraphQueryNative | undefined

/** Names the native build `native()` loads; only before its first use. */
export function useNative(at: string): void {
  if (loaded !== undefined && at !== path) {
    throw new Error(`The native build is already loaded from ${path}`)
  }
  path = at
}

/** The native build: the one `useNative` named, else `MICROGRAPH_NATIVE`, else this checkout's. */
export function native(): GraphQueryNative {
  if (loaded === undefined) {
    path ??=
      process.env['MICROGRAPH_NATIVE'] ??
      fileURLToPath(new URL('../../target/micrograph-native.node', import.meta.url))
    loaded = loadGraphQueryNative(path)
  }
  return loaded
}
