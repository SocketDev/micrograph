import {
  FACTS_SBOM_KINDS,
  FACTS_SBOM_SPEC,
} from '../format/document.js'
import { GraphBuilder, graphDocumentRecords } from '../graph/graph-builder.js'
import { graphRecordReader } from '../graph/graph-records.js'
import {
  factsSBOMNodeInputOf,
  factsSBOMNodeWithHost,
} from '../format/facts-sbom.generated.js'

import type { FactsSBOM, FactsSBOMKind } from '../format/document.js'
import type {
  GraphBuilderBatch,
  GraphBuilderNumbering,
  GraphBuilderSpec,
  GraphRewriteOptions,
} from '../graph/graph-builder.js'
import type { FactsSBOMNodeInput } from '../format/facts-sbom.generated.js'

export type { FactsSBOMNodeInput } from '../format/facts-sbom.generated.js'

type StoredInput = FactsSBOMNodeInput<string>

const SPEC = FACTS_SBOM_SPEC

const RECORD_RULES = [
  'E3',
  'E5',
  'E8',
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
  'W11',
  'W12',
  'W14',
] as const

export type FactsSBOMRecordRule = (typeof RECORD_RULES)[number]

export class FactsSBOMRecordError extends Error {
  constructor(
    readonly rule: FactsSBOMRecordRule,
    message: string,
  ) {
    super(message)
  }
}

export function factsSBOMRecordError(rule: string, message: string): FactsSBOMRecordError {
  const known = RECORD_RULES.find(name => name === rule)
  if (known === undefined) {
    throw new Error(`The spec names a rule ${rule} the types do not`)
  }
  return new FactsSBOMRecordError(known, message)
}

const FACTS_SBOM_BUILDER: GraphBuilderSpec<FactsSBOMKind, StoredInput> = {
  spec: SPEC,
  kinds: FACTS_SBOM_KINDS,
  inputOf: factsSBOMNodeInputOf,
  refuse: factsSBOMRecordError,
}

export type FactsSBOMNumbering = GraphBuilderNumbering<FactsSBOMKind>

export type FactsSBOMBatch<P> = GraphBuilderBatch<
  FactsSBOMKind,
  FactsSBOMNodeInput<P>,
  StoredInput
>

/** The builder, over FactsSBOM's spec. */
export class FactsSBOMStore<P> extends GraphBuilder<
  FactsSBOMKind,
  FactsSBOMNodeInput<P>,
  StoredInput
> {
  constructor(readonly idOf: (id: P) => string) {
    super(FACTS_SBOM_BUILDER, node => factsSBOMNodeWithHost(node, id => idOf(id)))
  }

  /** Takes a document's JSON text. The numbering is `doc`'s own (§3). The bytes must not change until it settles. */
  static async load<P>(
    doc: Uint8Array | string,
    idOf: (id: P) => string,
  ): Promise<{ store: FactsSBOMStore<P>; numbering: FactsSBOMNumbering }> {
    const store = new FactsSBOMStore(idOf)
    const numbering = await store.loadWritten(doc)
    return { store, numbering }
  }

  read<Q>(node: number, parse: (id: string) => Q): FactsSBOMNodeInput<Q> {
    return factsSBOMNodeWithHost(this.readStored(node), parse)
  }

  async document(): Promise<FactsSBOM> {
    const doc: FactsSBOM = JSON.parse(await this.text())
    return doc
  }
}

/** Refuses stores holding what the spec does not know (E8), unless `dropUnknown`; the result lists what it dropped. */
export async function composeFactsSBOMs<P>(
  idOf: (id: P) => string,
  stores: readonly FactsSBOMStore<P>[],
  options: GraphRewriteOptions = {},
): Promise<FactsSBOMStore<P>> {
  const composed = new FactsSBOMStore(idOf)
  for (const store of stores) {
    await composed.addStore(store, options)
  }
  return composed
}

/** A document's nodes in order, reading only the members §3 names. */
export async function factsSBOMNodesOf(doc: Uint8Array | string): Promise<StoredInput[]> {
  return graphDocumentRecords(SPEC, doc, factsSBOMRecordError, record => factsSBOMNodeInputOf(graphRecordReader(record)))
}
