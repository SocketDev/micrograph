import { existsSync } from 'node:fs'
import { dirname, isAbsolute, join } from 'node:path'
import { fileURLToPath } from 'node:url'

import { loadGraphQueryNative } from './engine-load.js'

import type { GraphQueryNative } from '../query/graph-query-native.js'

const PACKAGE = '@socketsecurity/micrograph'

let loaded: GraphQueryNative | undefined

// Bundlers that copy files named by `new URL(literal, import.meta.url)` point this at their copy.
// esbuild's CommonJS output empties import.meta; Next's webpack makes the URL relative.
function besideThisModule(): string | undefined {
  if (import.meta.url === undefined) {
    return undefined
  }
  const url = new URL('../../target/micrograph-native.node', import.meta.url)
  return url.protocol === 'file:' ? fileURLToPath(url) : undefined
}

// A bundle that copies nothing still runs where the package resolves from its entry script or working directory.
function inResolvedPackage(): string | undefined {
  const { createRequire } = process.getBuiltinModule('node:module')
  for (const from of [process.argv[1], join(process.cwd(), '/')]) {
    if (from === undefined || !isAbsolute(from)) {
      continue
    }
    try {
      return join(dirname(createRequire(from).resolve(`${PACKAGE}/engine`)), '../../target/micrograph-native.node')
    } catch (error) {
      if (!(error instanceof Error && 'code' in error && error.code === 'MODULE_NOT_FOUND')) {
        throw error
      }
    }
  }
  return undefined
}

function enginePath(): string {
  const beside = besideThisModule()
  if (beside !== undefined && existsSync(beside)) {
    return beside
  }
  const resolved = inResolvedPackage()
  if (resolved !== undefined && existsSync(resolved)) {
    return resolved
  }
  const tried = [beside, resolved ?? `${PACKAGE} as resolved from ${process.argv[1]} or ${process.cwd()}`]
  throw new Error(`No engine at ${[...new Set(tried)].filter((path) => path !== undefined).join(' or ')}`)
}

/** The Rust engine that ships with this package: its `target/micrograph-native.node`, a local build or the release asset for the platform. */
export function engine(): GraphQueryNative {
  loaded ??= loadGraphQueryNative(enginePath())
  return loaded
}
