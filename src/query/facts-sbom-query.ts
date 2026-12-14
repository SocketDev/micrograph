import { FACTS_SBOM_SPEC } from '../format/document.js'
import { GraphQueryEngine } from './graph-query.js'

import type { FactsSBOMOverlays } from '../overlay/overlay.js'

export type FactsSBOMQueryOptions = {
  /** Overlays whose packages may hide dependencies the document does not state. */
  readonly unresolvedOverlays?: readonly string[]
}

/** A query engine over a FactsSBOM's JSON text and its overlays. */
export function factsSBOMQueryEngine<P, Values>(
  document: Uint8Array,
  overlays: FactsSBOMOverlays<P, Values>,
  options: FactsSBOMQueryOptions = {},
): GraphQueryEngine {
  return new GraphQueryEngine(FACTS_SBOM_SPEC, document, {
    overlays,
    unresolvedOverlays: options.unresolvedOverlays ?? [],
  })
}

/** A query engine over what the store of `overlays` holds, as `GraphQueryEngine.ofStore` builds it. */
export function factsSBOMStoreQueryEngine<P, Values>(
  overlays: FactsSBOMOverlays<P, Values>,
  options: FactsSBOMQueryOptions = {},
): Promise<GraphQueryEngine> {
  return GraphQueryEngine.ofStore(overlays.store, { overlays, unresolvedOverlays: options.unresolvedOverlays ?? [] })
}
