import { engine } from '../engine/engine.js'
import { addUnknownParts, graphTextBytes, graphUnknownParts } from '../graph/graph-builder.js'
import { GraphBudgetError, engineError } from '../graph/graph-errors.js'
import { FactsSBOMOverlays } from '../overlay/overlay.js'
import { graphOverlayRefusal, nativeOverlayRegistries } from '../overlay/document-overlays.js'
import { FACTS_SBOM_BUILT_INS } from './facts-sbom-built-ins.js'
import { GraphTreeMeter } from '../overlay/subject-index.js'
import { FACTS_SBOM_SPEC } from './document.js'
import { factsSBOMRecordError } from '../store/store.js'

import type { GraphRewriteOptions } from '../graph/graph-builder.js'
import type { FactsSBOMLoadOptions } from '../overlay/overlay.js'
import type { GraphOverlayRegistry } from '../overlay/overlay-registry.js'
import type { NativeImported } from '../query/graph-query-native.js'

export type FactsSBOMReadableRule =
  | 'encoding'
  | 'grammar'
  | 'unknownPackage'
  | 'notCanonical'

export class FactsSBOMReadableError extends Error {
  constructor(
    readonly rule: FactsSBOMReadableRule,
    message: string,
  ) {
    super(message)
  }
}

/**
 * The overlays of a document or a readable form, whichever `text` is, given
 * whole or as pieces. Refuses a readable form's members and overlay names it does
 * not know, which it cannot hold (E8), unless `dropUnknown`; the result lists
 * what it dropped. Given pieces, holds only the piece it reads once the text
 * names its encoding.
 */
export async function importFactsSBOM<P, Values>(
  text: string | Uint8Array | AsyncIterable<Uint8Array>,
  idOf: (id: P) => string,
  registry: GraphOverlayRegistry<Values>,
  options: FactsSBOMLoadOptions & GraphRewriteOptions = {},
): Promise<FactsSBOMOverlays<P, Values>> {
  const { whole, pieces } = piecesOf(text)
  const meter = options.meter ?? new GraphTreeMeter(options.treeBudget)
  const limit = meter.limit - meter.used
  const reader = engine().textReader(
    FACTS_SBOM_SPEC.native,
    ...nativeOverlayRegistries(FACTS_SBOM_SPEC, registry, FACTS_SBOM_BUILT_INS),
    options.dropUnknown === true,
    Number.isFinite(limit) ? limit : null,
    whole === undefined,
  )
  let ended = false
  const read = reader.read()
  const end = (): void => {
    ended = true
  }
  read.then(end, end)
  try {
    for await (const piece of pieces) {
      if (ended) {
        break
      }
      await reader.push(piece).catch(end)
    }
  } finally {
    reader.end()
  }
  let imported: NativeImported
  try {
    imported = await read
  } catch (error) {
    const refused = importError(error)
    meter.charge(
      refused instanceof GraphBudgetError && refused.budget === 'treeBudget'
        ? limit + 1
        : reader.treeReads(),
    )
    throw refused
  }
  meter.charge(reader.treeReads())
  if (imported.document === undefined) {
    const kept = imported.kept ?? whole
    if (kept === undefined) {
      throw new Error('The engine kept no text')
    }
    return FactsSBOMOverlays.load(kept, idOf, registry, options)
  }
  const overlays = await FactsSBOMOverlays.load(imported.document, idOf, registry, { meter })
  addUnknownParts(overlays.store.dropped, graphUnknownParts(imported.unknown))
  return overlays
}

const PIECE = 1 << 20

function piecesOf(text: string | Uint8Array | AsyncIterable<Uint8Array>): {
  whole: Uint8Array | undefined
  pieces: Iterable<Uint8Array> | AsyncIterable<Uint8Array>
} {
  if (typeof text !== 'string' && !(text instanceof Uint8Array)) {
    return { whole: undefined, pieces: text }
  }
  const whole = graphTextBytes(text)
  const pieces: Uint8Array[] = []
  for (let at = 0; at < whole.length; at += PIECE) {
    pieces.push(whole.subarray(at, at + PIECE))
  }
  return { whole, pieces }
}

function importError(error: unknown): unknown {
  return engineError(error, factsSBOMRecordError, (kind, rule, message) =>
    kind === 'readable' && isReadableRule(rule)
      ? new FactsSBOMReadableError(rule, message)
      : graphOverlayRefusal(kind, rule, message),
  )
}

function isReadableRule(rule: string | undefined): rule is FactsSBOMReadableRule {
  return rule === 'encoding' || rule === 'grammar' || rule === 'unknownPackage' || rule === 'notCanonical'
}
