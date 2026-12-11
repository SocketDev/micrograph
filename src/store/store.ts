import { microSBOMBreak } from '../format/core-rules.js'
import {
  MICRO_SBOM_KINDS,
  MICRO_SBOM_SPEC,
  microSBOMSlotsOfForm,
} from '../format/document.js'
import {
  GraphBuilder,
  graphInputForm,
  graphInputKind,
} from '../graph/graph-builder.js'
import { graphRecordReader, parseGraphRecord } from '../graph/graph-records.js'
import {
  microSBOMNodeInputOf,
  microSBOMNodeWithHost,
} from '../format/micro-sbom.generated.js'

import type { MicroSBOMBreak } from '../format/core-rules.js'
import type { MicroSBOM, MicroSBOMKind, MicroSBOMSlot } from '../format/document.js'
import type {
  GraphBuilderBatch,
  GraphBuilderInput,
  GraphBuilderNumbering,
  GraphBuilderSpec,
} from '../graph/graph-builder.js'
import type { GraphRecord } from '../graph/graph-records.js'
import type { GraphForm, GraphNodeAccess } from '../graph/graph-spec.js'
import type { MicroSBOMNodeInput } from '../format/micro-sbom.generated.js'

export {
  documentChunks,
  documentChunks as microSBOMChunks,
} from '../graph/graph-builder.js'
export type { MicroSBOMNodeInput } from '../format/micro-sbom.generated.js'

type StoredInput = MicroSBOMNodeInput<string>

const SPEC = MICRO_SBOM_SPEC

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

export type MicroSBOMRecordRule = (typeof RECORD_RULES)[number]

export function microSBOMRecordRule(rule: string): MicroSBOMRecordRule {
  const known = RECORD_RULES.find(name => name === rule)
  if (known === undefined) {
    throw new Error(`The spec names a rule ${rule} the types do not`)
  }
  return known
}

export class MicroSBOMRecordError extends Error {
  constructor(
    readonly rule: MicroSBOMRecordRule | MicroSBOMBreak['rule'],
    message: string,
  ) {
    super(message)
  }
}

function refusal(rule: string, message: string): MicroSBOMRecordError {
  const known = RECORD_RULES.find(name => name === rule)
  return new MicroSBOMRecordError(
    known ?? microSBOMBreak({ rule, detail: message }).rule,
    message,
  )
}

function refuse(rule: string, message: string): never {
  throw refusal(rule, message)
}

const MICRO_SBOM_BUILDER: GraphBuilderSpec<MicroSBOMKind, StoredInput> = {
  spec: SPEC,
  kinds: MICRO_SBOM_KINDS,
  inputOf: microSBOMNodeInputOf,
  refuse: refusal,
}

export type MicroSBOMNumbering = GraphBuilderNumbering<MicroSBOMKind>

export type MicroSBOMBatch<P> = GraphBuilderBatch<
  MicroSBOMKind,
  MicroSBOMNodeInput<P>,
  StoredInput
>

/** The builder, over MicroSBOM's spec. */
export class MicroSBOMStore<P> extends GraphBuilder<
  MicroSBOMKind,
  MicroSBOMNodeInput<P>,
  StoredInput
> {
  constructor(readonly idOf: (id: P) => string) {
    super(MICRO_SBOM_BUILDER, node => microSBOMNodeWithHost(node, id => idOf(id)))
  }

  /**
   * Takes documents in §6's order. The numbering is `doc`'s own positions,
   * skipped records included.
   */
  static async load<P>(
    doc: readonly unknown[],
    idOf: (id: P) => string,
  ): Promise<{ store: MicroSBOMStore<P>; numbering: MicroSBOMNumbering }> {
    const store = new MicroSBOMStore(idOf)
    const numbering = await store.loadWritten(doc)
    return { store, numbering }
  }

  read<Q>(node: number, parse: (id: string) => Q): MicroSBOMNodeInput<Q> {
    return microSBOMNodeWithHost(this.readStored(node), parse)
  }

  async document(): Promise<MicroSBOM> {
    const doc: MicroSBOM = []
    for await (const text of this.records()) {
      doc.push(JSON.parse(text))
    }
    return doc
  }
}

export async function composeMicroSBOMs<P>(
  idOf: (id: P) => string,
  ...stores: MicroSBOMStore<P>[]
): Promise<MicroSBOMStore<P>> {
  const composed = new MicroSBOMStore(idOf)
  for (const store of stores) {
    await composed.addStore(store)
  }
  return composed
}

function inputForm(node: MicroSBOMNodeInput<unknown>): GraphForm {
  const fields: GraphBuilderInput = node
  return graphInputForm(SPEC, graphInputKind(SPEC, fields), fields)
}

export function microSBOMInputSlots(
  node: MicroSBOMNodeInput<unknown>,
): readonly MicroSBOMSlot[] {
  return microSBOMSlotsOfForm(
    graphInputKind(SPEC, node).index,
    inputForm(node).index,
  )
}

export function microSBOMInputAccess(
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

export function microSBOMRecordOf(
  record: unknown,
  at: number,
  refuseEmptyLists = false,
): GraphRecord | undefined {
  return parseGraphRecord(SPEC, record, at, refuseEmptyLists, refuse)
}

/** Only the members §3 names are read. */
export function microSBOMNodeOf(
  record: unknown,
  at: number,
  refuseEmptyLists = false,
): StoredInput | undefined {
  const read = microSBOMRecordOf(record, at, refuseEmptyLists)
  return read && microSBOMNodeInputOf(graphRecordReader(read))
}
