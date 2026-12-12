import { engine } from '../engine/engine.js'
import { GraphRecordError, engineError } from '../graph/graph-errors.js'
import { nativeGraphSpec } from '../graph/graph-builder.js'
import { graphDeclarationOf } from './overlay-declarations.js'
import { GraphOverlayError } from './overlay-forms.js'
import { graphOverlaySpecs, isGraphSharedSpec } from './overlay-registry.js'

import type { GraphSpec } from '../graph/graph-spec.js'
import type { NativeDocumentOverlays } from '../query/graph-query-native.js'
import type { GraphDeclared } from './overlay-declarations.js'
import type { GraphOverlayRule } from './overlay-forms.js'
import type { GraphOverlayDeclaration, GraphOverlayRegistry } from './overlay-registry.js'

export type GraphDocumentOverlay = {
  readonly key: string
  readonly name: string
  readonly subject: string
  readonly repeatable: boolean
  // In the one spelling a declaration writes (§8).
  readonly value: unknown
  // The types `value` names, by their indices in `types`.
  readonly uses: readonly number[]
  // False for a built-in, which documents never declare.
  readonly declared: boolean
  readonly registered: boolean
}

export type GraphDocumentType = {
  readonly name: string
  readonly shared: boolean
  readonly value: unknown
  readonly uses: readonly number[]
}

export type GraphDocumentOverlays = {
  // By key, in code-unit order.
  readonly overlays: readonly GraphDocumentOverlay[]
  // Each after those it uses, in the order a walk of the overlays by key finishes them.
  readonly types: readonly GraphDocumentType[]
}

const overlaySets = new WeakMap<object, string[]>()

/**
 * The overlays a document's JSON text has records of, read without their
 * values. The bytes must not change until it settles; each registry and map
 * of built-ins is read the first time it is passed.
 */
export async function graphDocumentOverlays<Values>(
  spec: GraphSpec,
  document: Uint8Array,
  registry: GraphOverlayRegistry<Values>,
  builtIns: ReadonlyMap<string, GraphOverlayDeclaration<unknown>>,
): Promise<GraphDocumentOverlays> {
  let listed: NativeDocumentOverlays
  try {
    listed = await engine().documentOverlaysOf(
      nativeGraphSpec(spec),
      document,
      setsOf(registry, () => graphOverlaySpecs(registry)),
      setsOf(builtIns, () => [...builtIns]),
    )
  } catch (error) {
    throw engineError(error, (rule, message) => new GraphRecordError(rule, message), overlayError)
  }
  return {
    overlays: listed.overlays.map(overlay => ({ ...overlay, value: parsed(overlay.value) })),
    types: listed.types.map(type => ({ ...type, value: parsed(type.value) })),
  }
}

function parsed(text: string): unknown {
  return JSON.parse(text)
}

function overlayError(kind: string, rule: string | undefined, message: string): Error | undefined {
  if (kind !== 'overlay' || rule === undefined || !isGraphOverlayRule(rule)) {
    return undefined
  }
  const pair: unknown = JSON.parse(message)
  if (!Array.isArray(pair) || typeof pair[0] !== 'string' || typeof pair[1] !== 'string') {
    return undefined
  }
  return new GraphOverlayError(rule, pair[0], pair[1])
}

function isGraphOverlayRule(rule: string): rule is GraphOverlayRule {
  return rule === 'O1' || rule === 'O2' || rule === 'O3' || rule === 'O4'
}

function setsOf(
  of: object,
  entries: () => readonly (readonly [string, GraphOverlayDeclaration<unknown>])[],
): string[] {
  let sets = overlaySets.get(of)
  if (!sets) {
    sets = entries().map(([name, spec]) => overlaySet(name, spec))
    overlaySets.set(of, sets)
  }
  return sets
}

// One set per entry, so types of one name in two entries stay apart.
function overlaySet(name: string, spec: GraphOverlayDeclaration<unknown>): string {
  const declared = graphDeclarationOf(name, spec)
  const digests = new Map<string, string>()
  const types = new Map<string, unknown>()
  const shared: string[] = []
  const add = (uses: readonly GraphDeclared[]): void => {
    for (const use of uses) {
      const known = digests.get(use.name)
      if (known !== undefined) {
        if (known !== use.digest) {
          throw new Error(`Overlay ${name} names two types ${use.name}`)
        }
        continue
      }
      digests.set(use.name, use.digest)
      types.set(use.name, use.value)
      if (use.shared) {
        shared.push(use.name)
      }
      add(use.uses)
    }
  }
  add(declared.uses)
  if (isGraphSharedSpec(spec)) {
    types.set(name, declared.value)
    return JSON.stringify({ types: Object.fromEntries(types), shared: [name, ...shared], overlays: [] })
  }
  const overlay = {
    name,
    subject: spec.subject,
    repeatable: spec.repeatable,
    value: declared.value,
    written: spec.written ?? true,
  }
  return JSON.stringify({ types: Object.fromEntries(types), shared, overlays: [overlay] })
}
