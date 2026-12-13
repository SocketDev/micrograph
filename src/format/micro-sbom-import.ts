import { engine } from '../engine/engine.js'
import { addUnknownParts, graphTextBytes, graphUnknownParts } from '../graph/graph-builder.js'
import { GraphBudgetError, engineCall, engineError } from '../graph/graph-errors.js'
import { MicroSBOMOverlays } from '../overlay/overlay.js'
import { graphOverlayRefusal, nativeOverlayRegistries } from '../overlay/document-overlays.js'
import { MICRO_SBOM_BUILT_INS } from './micro-sbom-built-ins.js'
import { GraphTreeMeter } from '../overlay/subject-index.js'
import { MICRO_SBOM_SPEC } from './document.js'
import { microSBOMRecordError } from '../store/store.js'

import type { GraphRewriteOptions } from '../graph/graph-builder.js'
import type { MicroSBOMLoadOptions } from '../overlay/overlay.js'
import type { GraphOverlayRegistry } from '../overlay/overlay-registry.js'
import type { NativeImported, NativeMacrographReader } from '../query/graph-query-native.js'

export type MicroSBOMMacrographRule =
  | 'encoding'
  | 'grammar'
  | 'unknownPackage'
  | 'notCanonical'

export class MicroSBOMMacrographError extends Error {
  constructor(
    readonly rule: MicroSBOMMacrographRule,
    message: string,
  ) {
    super(message)
  }
}

/**
 * The overlays of a micrograph or a macrograph, whichever `text` is. Refuses
 * a macrograph's members and overlay names it does not know, which it cannot
 * hold (E8), unless `dropUnknown`; the result lists what it dropped.
 */
export async function importMicroSBOM<P, Values>(
  text: string | Uint8Array,
  idOf: (id: P) => string,
  registry: GraphOverlayRegistry<Values>,
  options: MicroSBOMLoadOptions & GraphRewriteOptions = {},
): Promise<MicroSBOMOverlays<P, Values>> {
  const bytes = graphTextBytes(text)
  const encoding = await engineCall(() => engine().encodingOf(bytes))
  if (encoding === 'micrograph') {
    return MicroSBOMOverlays.load(bytes, idOf, registry, options)
  }
  if (encoding !== 'macrograph') {
    throw new MicroSBOMMacrographError(
      'encoding',
      'The text is neither a micrograph nor a macrograph',
    )
  }
  const meter = options.meter ?? new GraphTreeMeter(options.treeBudget)
  const limit = meter.limit - meter.used
  let reader: NativeMacrographReader | undefined
  let imported: NativeImported
  try {
    reader = engine().macrographReader(
      MICRO_SBOM_SPEC.native,
      ...nativeOverlayRegistries(MICRO_SBOM_SPEC, registry, MICRO_SBOM_BUILT_INS),
      bytes,
      options.dropUnknown === true,
      Number.isFinite(limit) ? limit : null,
    )
    imported = await reader.read()
  } catch (error) {
    const refused = importError(error)
    meter.charge(
      refused instanceof GraphBudgetError && refused.budget === 'treeBudget'
        ? limit + 1
        : (reader?.treeReads() ?? 0),
    )
    throw refused
  }
  meter.charge(reader.treeReads())
  const overlays = await MicroSBOMOverlays.load(imported.document, idOf, registry, { meter })
  addUnknownParts(overlays.store.dropped, graphUnknownParts(imported.unknown))
  return overlays
}

function importError(error: unknown): unknown {
  return engineError(error, microSBOMRecordError, (kind, rule, message) =>
    kind === 'macrograph' && isMacrographRule(rule)
      ? new MicroSBOMMacrographError(rule, message)
      : graphOverlayRefusal(kind, rule, message),
  )
}

function isMacrographRule(rule: string | undefined): rule is MicroSBOMMacrographRule {
  return rule === 'grammar' || rule === 'unknownPackage' || rule === 'notCanonical'
}
