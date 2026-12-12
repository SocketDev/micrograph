import { MICRO_SBOM_SPEC } from '../format/document.js'
import { GraphQueryEngine } from './graph-query.js'

import type { MicroSBOMOverlays } from '../overlay/overlay.js'

export type MicroSBOMQueryOptions = {
  /** Overlays whose packages may hide dependencies the document does not state. */
  readonly unresolvedOverlays?: readonly string[]
}

/** A query engine over a MicroSBOM's JSON text and its overlays. */
export function microSBOMQueryEngine<P, Values>(
  document: Uint8Array,
  overlays: MicroSBOMOverlays<P, Values>,
  options: MicroSBOMQueryOptions = {},
): GraphQueryEngine {
  return new GraphQueryEngine(MICRO_SBOM_SPEC, document, {
    overlays,
    unresolvedOverlays: options.unresolvedOverlays ?? [],
  })
}

/** A query engine over what the store of `overlays` holds, as `GraphQueryEngine.ofStore` builds it. */
export function microSBOMStoreQueryEngine<P, Values>(
  overlays: MicroSBOMOverlays<P, Values>,
  options: MicroSBOMQueryOptions = {},
): Promise<GraphQueryEngine> {
  return GraphQueryEngine.ofStore(overlays.store, { overlays, unresolvedOverlays: options.unresolvedOverlays ?? [] })
}
