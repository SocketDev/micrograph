import { MICRO_SBOM_SPEC } from './document.js'
import { bindGraphExtensions } from '../graph/graph-extensions.js'
import { graphNodePlace } from '../graph/graph-layout.js'
import {
  graphCoreProblems,
  graphExtensionProblems,
} from '../graph/graph-validate.js'
import { LOCKFILE_FORM } from '../lockfile/lockfile-form.js'
import {
  GraphOverlayError,
  documentSubjectGraph,
  graphItemReader,
  graphOverlayRecords,
  graphOverlaysAmong,
  graphOverlayValueCheck,
  microSBOMOverlayValues,
} from '../overlay/overlay.js'
import { GraphOverlayOwners } from '../overlay/overlay-declarations.js'
import {
  defineGraphOverlayRegistry,
  isGraphSharedSpec,
  isGraphOverlayName,
} from '../overlay/overlay-registry.js'
import { MICRO_SBOM_BUILT_INS } from './micro-sbom-built-ins.js'
import { GraphRecordReader, graphItemBudget } from '../overlay/overlay-records.js'

import type { GraphItemReader } from '../overlay/overlay-items.js'
import type { GraphOverlayRegistry } from '../overlay/overlay-registry.js'

const SPEC = MICRO_SBOM_SPEC

const EXTENSIONS = bindGraphExtensions(SPEC, [LOCKFILE_FORM])

const MICRO_SBOM_RULES = [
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

export type MicroSBOMRule = (typeof MICRO_SBOM_RULES)[number]

/** A break, at the record of `block` it names by its index there. */
export type MicroSBOMProblem = {
  rule: MicroSBOMRule
  block?: string
  at?: number
  detail: string
}

export type MicroSBOMValidateOptions = {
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
export async function validateMicroSBOM<Values>(
  doc: unknown,
  registry: GraphOverlayRegistry<Values>,
  { lockfileForm = true, itemBudget }: MicroSBOMValidateOptions = {},
): Promise<MicroSBOMProblem[]> {
  defineGraphOverlayRegistry(registry)
  const core = await graphCoreProblems(SPEC, doc)
  const problems: MicroSBOMProblem[] = core.problems.map(problem => ({
    ...problem,
    rule: rule(problem.rule),
  }))
  if (!core.graph) {
    return problems
  }
  const { records: nodes, layout } = core.graph

  const owners = GraphOverlayOwners.of(registry, MICRO_SBOM_BUILT_INS)
  let overlays: ReturnType<typeof graphOverlayRecords>
  try {
    overlays = graphOverlayRecords(layout, owners)
  } catch (error) {
    if (!(error instanceof GraphOverlayError)) {
      throw error
    }
    return [{ rule: error.rule, detail: error.message }]
  }
  const { declarations, scoped: scopedRecords, chunks } = overlays
  const declarationAt = new Map<string, number>()
  for (const [at, { exact }] of declarations) {
    const first = declarationAt.get(exact)
    if (first !== undefined) {
      problems.push({
        rule: 'W8',
        block: SPEC.declarations.name,
        at,
        detail: `a declaration equal to declaration ${first}`,
      })
    }
    declarationAt.set(exact, at)
  }
  const reader = new GraphRecordReader(chunks, itemBudget ?? graphItemBudget(doc))
  const chunkAt = new Map<string, number>()
  const block = SPEC.chunks.name
  for (const [at, { name, value }] of chunks) {
    const text = jsonText(value, reader.texts.listText)
    if (text === undefined) {
      problems.push({
        rule: 'O3',
        block,
        at,
        detail: `overlay ${owners.written(name)} has a chunk with no JSON value`,
      })
      continue
    }
    const key = `${name}|${text}`
    const first = chunkAt.get(key)
    if (first !== undefined) {
      problems.push({
        rule: 'W8',
        block,
        at,
        detail: `a chunk equal to ${block} ${first}`,
      })
    }
    chunkAt.set(key, at)
    if (!/\/chunks?$/.test(name)) {
      problems.push({
        rule: 'O1',
        block,
        at,
        detail: `overlay ${owners.written(name)} has a chunk that is no chunk of a list`,
      })
    }
  }
  const failed = (error: unknown) => {
    if (!(error instanceof GraphOverlayError)) {
      throw error
    }
    problems.push({ rule: error.rule, detail: owners.writtenError(error).message })
  }
  let items: GraphItemReader | undefined
  try {
    items = await graphItemReader(owners, scopedRecords, reader)
  } catch (error) {
    failed(error)
  }
  const registered = graphOverlaysAmong(owners, scopedRecords)
  const walked = items
    ? await microSBOMOverlayValues(
        documentSubjectGraph(nodes),
        registered,
        reader,
        items,
      )
    : []
  let everyValueRead = true
  for (const [at, overlay] of items ? registered.entries() : []) {
    const values = walked[at]
    if (values === undefined) {
      throw new Error(`Overlay ${owners.written(overlay.name)} was not walked`)
    }
    if (values instanceof GraphOverlayError) {
      problems.push({ rule: values.rule, detail: owners.writtenError(values).message })
      everyValueRead = false
      continue
    }
    const check = graphOverlayValueCheck(overlay, reader.texts.text)
    for (const { path, value } of values) {
      const refused = check(value)
      if (refused instanceof GraphOverlayError) {
        problems.push({
          rule: refused.rule,
          detail: `${owners.writtenError(refused).message}, at [${path.map(position => graphNodePlace(layout, position).at).join(',')}]`,
        })
      }
    }
  }

  try {
    items?.finish(everyValueRead)
  } catch (error) {
    failed(error)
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
      const subject = isGraphSharedSpec(spec)
        ? undefined
        : SPEC.subjects.get(spec.subject)
      const values = scopedRecords.has(name)
        ? walked[registered.findIndex(overlay => overlay.name === name)]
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

function rule(name: string): MicroSBOMRule {
  const known = MICRO_SBOM_RULES.find(rule => rule === name)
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
