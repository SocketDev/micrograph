import { engine } from '../engine/engine.js'
import { engineCall } from './graph-errors.js'
import { graphValueBytes, nativeGraphSpec } from './graph-builder.js'

import type { GraphSpec } from './graph-spec.js'
import type { NativeOverlayPaths } from '../query/graph-query-native.js'

/** A break, at the record of `block` it names by its index there. */
export type GraphProblem = {
  readonly rule: string
  readonly block?: string
  readonly at?: number
  readonly detail: string
}

/**
 * The spec's rules on a document's JSON text; overlays are the host's.
 * Breaks of a record's members or targets are reported alone, as later rules
 * read edges. Throws a `GraphTextError` for text that is not I-JSON or nests
 * past `GRAPH_MAX_DEPTH`. The bytes must not change until it settles.
 */
export async function graphCoreProblems(spec: GraphSpec, bytes: Uint8Array): Promise<GraphProblem[]> {
  return engineCall(() => engine().coreProblemsOf(nativeGraphSpec(spec), bytes))
}

/**
 * The spec's extensions on the JSON text of a document whose own rules hold,
 * given the paths of the overlays they read.
 */
export async function graphExtensionProblems(
  spec: GraphSpec,
  bytes: Uint8Array,
  overlays: readonly NativeOverlayPaths[] = [],
): Promise<GraphProblem[]> {
  if (!spec.extensions.length) {
    return []
  }
  const native = nativeGraphSpec(spec)
  const problems = await engineCall(() => engine().extensionProblemsOf(native, bytes, [...overlays]))
  const rules = new Set(spec.extensions.map(({ rule }) => rule))
  return problems.map(({ rule, block, at, detail }) => {
    if (!rules.has(rule)) {
      throw new Error(`The engine breaks ${rule} on a document whose own rules hold`)
    }
    return {
      rule,
      ...(block === undefined ? {} : { block }),
      ...(at === undefined ? {} : { at }),
      detail,
    }
  })
}

/** A spec's own rules and extensions, for a spec with no overlays. */
export async function validateGraph(spec: GraphSpec, doc: unknown): Promise<GraphProblem[]> {
  const bytes = await graphValueBytes(doc)
  const problems = await graphCoreProblems(spec, bytes)
  return problems.length ? problems : graphExtensionProblems(spec, bytes)
}
