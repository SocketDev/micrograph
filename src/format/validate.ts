import { RICH_SBOM_SPEC } from './document.js'
import { bindGraphExtensions } from '../graph/graph-extensions.js'
import {
  graphCoreProblems,
  graphExtensionProblems,
} from '../graph/graph-validate.js'
import { LOCKFILE_FORM } from '../lockfile/lockfile-form.js'
import {
  GraphOverlayError,
  documentSubjectGraph,
  graphRecordReader,
  registeredGraphOverlays,
  richSBOMOverlayRecords,
  graphOverlayValueCheck,
  GraphValueTexts,
  richSBOMOverlayValues,
} from '../overlay/overlay.js'
import {
  defineGraphOverlayRegistry,
  isGraphBodySpec,
  isGraphOverlayName,
} from '../overlay/overlay-registry.js'
import { graphItemBudget } from '../overlay/overlay-records.js'
import { RichSBOMRecordError } from '../store/store.js'

import type { GraphValueType } from '../graph/graph-spec.js'
import type { GraphOverlayRegistry } from '../overlay/overlay-registry.js'

const SPEC = RICH_SBOM_SPEC

const EXTENSIONS = bindGraphExtensions(SPEC, [LOCKFILE_FORM])

const RICH_SBOM_RULES = [
  'W0',
  'W1',
  'W2',
  'W3',
  'W3b',
  'W3c',
  'W3d',
  'W4',
  'W5',
  'W6',
  'W7',
  'W8',
  'W10',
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

export type RichSBOMRule = (typeof RICH_SBOM_RULES)[number]

export type RichSBOMProblem = {
  rule: RichSBOMRule
  at?: number
  detail: string
}

export type RichSBOMValidateOptions = {
  // W13 costs the size of every group's tree, which an untrusted document can
  // make far larger than itself.
  readonly lockfileForm?: boolean
  // As loading takes it (`GraphOverlayLoadOptions`).
  readonly itemBudget?: number
}

/**
 * Breaks of W1 or W2 are reported alone, as later rules read edges; overlays
 * are checked once the core breaks none.
 */
export async function validateRichSBOM<Values>(
  doc: readonly unknown[],
  registry: GraphOverlayRegistry<Values>,
  { lockfileForm = true, itemBudget }: RichSBOMValidateOptions = {},
): Promise<RichSBOMProblem[]> {
  defineGraphOverlayRegistry(registry)
  const core = await graphCoreProblems(SPEC, doc)
  const problems: RichSBOMProblem[] = core.problems.map(problem => ({
    ...problem,
    rule: rule(problem.rule),
  }))
  if (!core.graph) {
    return problems
  }
  const { records: nodes } = core.graph

  let overlays: ReturnType<typeof richSBOMOverlayRecords>
  try {
    overlays = richSBOMOverlayRecords(doc)
  } catch (error) {
    if (
      !(error instanceof GraphOverlayError) &&
      !(error instanceof RichSBOMRecordError)
    ) {
      throw error
    }
    return [{ rule: error.rule, detail: error.message }]
  }
  const { scoped: scopedRecords, bodies } = overlays
  const reader = graphRecordReader(
    registry,
    bodies,
    itemBudget ?? graphItemBudget(doc),
  )
  const texts = new GraphValueTexts()
  // Values first, so a body they read is counted once.
  const registered = registeredGraphOverlays(registry, scopedRecords)
  const known = registered.flatMap(overlay =>
    overlay instanceof GraphOverlayError ? [] : [overlay],
  )
  const walked = await richSBOMOverlayValues(
    documentSubjectGraph(doc, nodes),
    known,
    reader,
  )
  const bodyAt = new Map<string, number>()
  const checks: { at: number; name: string; type: GraphValueType; slot: number }[] = []
  for (const [at, { name, value }] of bodies) {
    const text = jsonText(value, texts.text)
    if (text === undefined) {
      problems.push({
        rule: 'O3',
        at,
        detail: `overlay ${name} has a body with no JSON value`,
      })
      continue
    }
    const key = `${name}|${text}`
    const first = bodyAt.get(key)
    if (first !== undefined) {
      problems.push({
        rule: 'W8',
        at,
        detail: `a body equal to record ${first}`,
      })
    }
    bodyAt.set(key, at)
    if (!isGraphOverlayName(registry, name)) {
      continue
    }
    const spec = registry[name]
    if (!isGraphBodySpec(spec)) {
      problems.push({
        rule: 'O1',
        at,
        detail: `overlay ${name} has a body, not a scope`,
      })
    } else {
      checks.push({ at, name, type: spec.value, slot: problems.length })
    }
  }
  // Holders before the bodies they hold, as values read them, so each body
  // is counted once.
  for (const { at, name, type, slot } of checks.toReversed()) {
    try {
      reader.body(name, at, type, Number.POSITIVE_INFINITY)
    } catch (error) {
      if (!(error instanceof GraphOverlayError)) {
        throw error
      }
      problems.splice(slot, 0, { rule: error.rule, at, detail: error.message })
    }
  }
  for (const overlay of registered) {
    if (overlay instanceof GraphOverlayError) {
      problems.push({ rule: overlay.rule, detail: overlay.message })
      continue
    }
    const values = walked[known.indexOf(overlay)]
    if (values === undefined) {
      throw new Error(`Overlay ${overlay.name} was not walked`)
    }
    if (values instanceof GraphOverlayError) {
      problems.push({ rule: values.rule, detail: values.message })
      continue
    }
    const check = graphOverlayValueCheck(overlay, texts.text)
    for (const { path, value } of values) {
      const refused = check(value)
      if (refused instanceof GraphOverlayError) {
        problems.push({
          rule: refused.rule,
          detail: `${refused.message}, at [${path.join(',')}]`,
        })
      }
    }
  }

  if (!lockfileForm) {
    return problems
  }
  for (const problem of await graphExtensionProblems(
    EXTENSIONS,
    core.graph,
    name => {
      if (!isGraphOverlayName(registry, name)) {
        return undefined
      }
      const spec = registry[name]
      const subject = isGraphBodySpec(spec)
        ? undefined
        : SPEC.subjects.get(spec.subject)
      const values = scopedRecords.has(name)
        ? walked[known.findIndex(overlay => overlay.name === name)]
        : []
      return subject && Array.isArray(values)
        ? { subject, paths: values.map(({ path }) => path) }
        : undefined
    },
  )) {
    problems.push({ ...problem, rule: rule(problem.rule) })
  }
  return problems
}

function rule(name: string): RichSBOMRule {
  const known = RICH_SBOM_RULES.find(rule => rule === name)
  if (known === undefined) {
    throw new Error(`The spec names a rule ${name} the types do not`)
  }
  return known
}

function jsonText(
  value: unknown,
  textOf: (value: unknown) => string,
): string | undefined {
  if (value === undefined) {
    return undefined
  }
  try {
    return textOf(value)
  } catch {
    return undefined
  }
}
