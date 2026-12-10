import { richSBOMBreak } from '../format/core-rules.js'
import {
  RICH_SBOM_KINDS,
  RICH_SBOM_SPEC,
  richSBOMSlotsOfForm,
} from '../format/document.js'
import {
  GraphBuilder,
  graphInputForm,
  graphInputKind,
} from '../graph/graph-builder.js'
import { graphRecordReader, parseGraphRecord } from '../graph/graph-records.js'
import {
  richSBOMNodeInputOf,
  richSBOMNodeWithHost,
} from '../format/rich-sbom.generated.js'

import type { RichSBOMBreak } from '../format/core-rules.js'
import type { RichSBOM, RichSBOMKind, RichSBOMSlot } from '../format/document.js'
import type {
  GraphBuilderBatch,
  GraphBuilderInput,
  GraphBuilderNumbering,
  GraphBuilderSpec,
} from '../graph/graph-builder.js'
import type { GraphRecord } from '../graph/graph-records.js'
import type { GraphForm, GraphNodeAccess } from '../graph/graph-spec.js'
import type { RichSBOMNodeInput } from '../format/rich-sbom.generated.js'

export {
  documentChunks,
  documentChunks as richSBOMChunks,
} from '../graph/graph-builder.js'
export type { RichSBOMNodeInput } from '../format/rich-sbom.generated.js'

type StoredInput = RichSBOMNodeInput<string>

const SPEC = RICH_SBOM_SPEC

const RECORD_RULES = [
  'E3',
  'E5',
  'W0',
  'W1',
  'W2',
  'W3',
  'W3b',
  'W3c',
  'W3d',
  'W4',
  'W5',
  'W8',
  'W10',
  'W11',
  'W12',
  'W14',
] as const

export type RichSBOMRecordRule = (typeof RECORD_RULES)[number]

export function richSBOMRecordRule(rule: string): RichSBOMRecordRule {
  const known = RECORD_RULES.find(name => name === rule)
  if (known === undefined) {
    throw new Error(`The spec names a rule ${rule} the types do not`)
  }
  return known
}

export class RichSBOMRecordError extends Error {
  constructor(
    readonly rule: RichSBOMRecordRule | RichSBOMBreak['rule'],
    message: string,
  ) {
    super(message)
  }
}

function refusal(rule: string, message: string): RichSBOMRecordError {
  const known = RECORD_RULES.find(name => name === rule)
  return new RichSBOMRecordError(
    known ?? richSBOMBreak({ rule, detail: message }).rule,
    message,
  )
}

function refuse(rule: string, message: string): never {
  throw refusal(rule, message)
}

const RICH_SBOM_BUILDER: GraphBuilderSpec<RichSBOMKind, StoredInput> = {
  spec: SPEC,
  kinds: RICH_SBOM_KINDS,
  inputOf: richSBOMNodeInputOf,
  refuse: refusal,
}

export type RichSBOMNumbering = GraphBuilderNumbering<RichSBOMKind>

export type RichSBOMBatch<P> = GraphBuilderBatch<
  RichSBOMKind,
  RichSBOMNodeInput<P>,
  StoredInput
>

/** The builder of §6, over Rich SBOM's spec. */
export class RichSBOMStore<P> extends GraphBuilder<
  RichSBOMKind,
  RichSBOMNodeInput<P>,
  StoredInput
> {
  constructor(readonly idOf: (id: P) => string) {
    super(RICH_SBOM_BUILDER, node => richSBOMNodeWithHost(node, id => idOf(id)))
  }

  /**
   * Takes documents in §6's order. The numbering is `doc`'s own positions,
   * skipped records included.
   */
  static async load<P>(
    doc: readonly unknown[],
    idOf: (id: P) => string,
  ): Promise<{ store: RichSBOMStore<P>; numbering: RichSBOMNumbering }> {
    const store = new RichSBOMStore(idOf)
    const numbering = await store.loadWritten(doc)
    return { store, numbering }
  }

  read<Q>(node: number, parse: (id: string) => Q): RichSBOMNodeInput<Q> {
    return richSBOMNodeWithHost(this.readStored(node), parse)
  }

  async document(): Promise<RichSBOM> {
    const doc: RichSBOM = []
    for await (const text of this.records()) {
      doc.push(JSON.parse(text))
    }
    return doc
  }
}

export async function composeRichSBOMs<P>(
  idOf: (id: P) => string,
  ...stores: RichSBOMStore<P>[]
): Promise<RichSBOMStore<P>> {
  const composed = new RichSBOMStore(idOf)
  for (const store of stores) {
    await composed.addStore(store)
  }
  return composed
}

function inputForm(node: RichSBOMNodeInput<unknown>): GraphForm {
  const fields: GraphBuilderInput = node
  return graphInputForm(SPEC, graphInputKind(SPEC, fields), fields)
}

export function richSBOMInputSlots(
  node: RichSBOMNodeInput<unknown>,
): readonly RichSBOMSlot[] {
  return richSBOMSlotsOfForm(
    graphInputKind(SPEC, node).index,
    inputForm(node).index,
  )
}

export function richSBOMInputAccess(
  nodes: readonly (StoredInput | undefined)[],
): { access: GraphNodeAccess; lists: (readonly number[])[][] } {
  const forms = nodes.map(node => (node ? inputForm(node) : undefined))
  const lists = nodes.map((node, at) => {
    const fields: GraphBuilderInput | undefined = node
    return (forms[at]?.slots ?? []).map(({ name }) => {
      const value = fields?.[name]
      if (typeof value === 'number') {
        return [value]
      }
      const entries: readonly unknown[] = Array.isArray(value) ? value : []
      return entries.filter(entry => typeof entry === 'number')
    })
  })
  const nodeAt = (at: number) => {
    const node = nodes[at]
    if (!node) {
      throw new Error(`No node at ${at}`)
    }
    return node
  }
  const access: GraphNodeAccess = {
    kindOf: at => graphInputKind(SPEC, nodeAt(at)).index,
    formOf: at => forms[at] ?? inputForm(nodeAt(at)),
    targetsOf: (at, slot) => lists[at]?.[slot] ?? [],
    stringOf: (at, column) => {
      const fields: GraphBuilderInput = nodeAt(at)
      const field = graphInputKind(SPEC, fields).strings[column]
      return field === undefined ? undefined : fields[field.name]
    },
  }
  return { access, lists }
}

export function richSBOMRecordOf(
  record: unknown,
  at: number,
  refuseEmptyLists = false,
): GraphRecord | undefined {
  return parseGraphRecord(SPEC, record, at, refuseEmptyLists, refuse)
}

/** Only the members §3 names are read. */
export function richSBOMNodeOf(
  record: unknown,
  at: number,
  refuseEmptyLists = false,
): StoredInput | undefined {
  const read = richSBOMRecordOf(record, at, refuseEmptyLists)
  return read && richSBOMNodeInputOf(graphRecordReader(read))
}
