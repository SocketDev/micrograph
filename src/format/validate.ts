import { FACTS_SBOM_SPEC } from './document.js'
import { engine } from '../engine/engine.js'
import { graphTextBytes, graphUnknownParts } from '../graph/graph-builder.js'
import { graphOverlayEngineError, nativeOverlayRegistries } from '../overlay/document-overlays.js'
import { checkGraphOverlayRegistry } from '../overlay/overlay-registry.js'
import { FACTS_SBOM_BUILT_INS } from './facts-sbom-built-ins.js'

import type { GraphUnknownPart } from '../graph/graph-builder.js'
import type { GraphOverlayRegistry } from '../overlay/overlay-registry.js'
import type { NativeProblem, NativeValidation } from '../query/graph-query-native.js'

const SPEC = FACTS_SBOM_SPEC

const FACTS_SBOM_RULES = [
  'W0',
  'W1',
  'W2',
  'W3',
  'W3b',
  'W3c',
  'W3d',
  'W4',
  'W5',
  'W7',
  'W8',
  'W11',
  'W12',
  'W13',
  'W14',
  'E3',
  'E5',
  'O1',
  'O2',
  'O3',
  'O4',
] as const

export type FactsSBOMRule = (typeof FACTS_SBOM_RULES)[number]

/** A break, at the record of `block` it names by its index there. */
export type FactsSBOMProblem = {
  rule: FactsSBOMRule
  block?: string
  at?: number
  detail: string
}

/** Its breaks; what its reader does not know and reads around (E3); the workspaces whose W13 it cannot judge for that. */
export type FactsSBOMValidation = {
  readonly problems: FactsSBOMProblem[]
  readonly unknown: GraphUnknownPart[]
  readonly unchecked: FactsSBOMProblem[]
}

export type FactsSBOMValidateOptions = {
  // W13 costs the size of every group's tree, which an untrusted document can
  // make far larger than itself.
  readonly lockfileForm?: boolean
  // As loading takes it (`GraphOverlayLoadOptions`).
  readonly itemBudget?: number
  // Bounds the subject trees listed and the subjects the overlay walk visits.
  readonly treeBudget?: number
}

/**
 * A document's JSON text, checked by the engine: breaks of W1 or W2 are
 * reported alone, as later rules read edges; overlays and the lockfile form
 * are checked once the core breaks none. Throws a `GraphTextError` for text
 * that is not I-JSON, and a `GraphBudgetError` past `itemBudget` or
 * `treeBudget`.
 */
export async function validateFactsSBOM<Values>(
  document: Uint8Array | string,
  registry: GraphOverlayRegistry<Values>,
  options: FactsSBOMValidateOptions = {},
): Promise<FactsSBOMProblem[]> {
  return (await factsSBOMValidation(document, registry, options)).problems
}

/** As `validateFactsSBOM`, with what it read around. */
export async function factsSBOMValidation<Values>(
  document: Uint8Array | string,
  registry: GraphOverlayRegistry<Values>,
  { lockfileForm = true, itemBudget, treeBudget }: FactsSBOMValidateOptions = {},
): Promise<FactsSBOMValidation> {
  checkGraphOverlayRegistry(registry)
  const bytes = graphTextBytes(document)
  let validation: NativeValidation
  try {
    validation = await engine().validateOf(
      SPEC.native,
      bytes,
      ...nativeOverlayRegistries(SPEC, registry, FACTS_SBOM_BUILT_INS),
      {
        lockfileForm,
        ...(itemBudget === undefined ? {} : { itemBudget }),
        ...(treeBudget === undefined ? {} : { treeBudget }),
      },
    )
  } catch (error) {
    throw graphOverlayEngineError(error)
  }
  return {
    problems: validation.problems.map(typed),
    unknown: graphUnknownParts(validation.unknown),
    unchecked: validation.unchecked.map(typed),
  }
}

function typed(problem: NativeProblem): FactsSBOMProblem {
  return { ...problem, rule: rule(problem.rule) }
}

function rule(name: string): FactsSBOMRule {
  const known = FACTS_SBOM_RULES.find(rule => rule === name)
  if (known === undefined) {
    throw new Error(`The spec names a rule ${name} the types do not`)
  }
  return known
}
