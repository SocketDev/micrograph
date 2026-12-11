import { MICRO_SBOM_SPEC } from '../format/document.js'
import { GraphQueryEngine } from './graph-query.js'

import type { MicroSBOMOverlays } from '../overlay/overlay.js'
import type { GraphQueryNative } from './graph-query-native.js'

export type MicroSBOMQueryOptions = {
  /** Overlays whose packages may hide dependencies the document does not state. */
  readonly unresolvedOverlays?: readonly string[]
}

/** A query engine over a MicroSBOM's JSON text and its overlays. */
export function microSBOMQueryEngine<P, Values>(
  native: GraphQueryNative,
  document: Uint8Array,
  overlays: MicroSBOMOverlays<P, Values>,
  options: MicroSBOMQueryOptions = {},
): GraphQueryEngine {
  return new GraphQueryEngine(native, MICRO_SBOM_SPEC, document, {
    overlays,
    unresolvedOverlays: options.unresolvedOverlays ?? [],
  })
}
