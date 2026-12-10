import { RICH_SBOM_SPEC } from '../format/document.js'
import { GraphQueryEngine } from './graph-query.js'

import type { RichSBOMOverlays } from '../overlay/overlay.js'
import type { GraphQueryNative } from './graph-query-native.js'

export type RichSBOMQueryOptions = {
  /** Overlays whose packages may hide dependencies the document does not state. */
  readonly unresolvedOverlays?: readonly string[]
}

/** A query engine over a Rich SBOM's JSON text and its overlays. */
export function richSBOMQueryEngine<P, Values>(
  native: GraphQueryNative,
  document: Uint8Array,
  overlays: RichSBOMOverlays<P, Values>,
  options: RichSBOMQueryOptions = {},
): GraphQueryEngine {
  return new GraphQueryEngine(native, RICH_SBOM_SPEC, document, {
    overlays,
    unresolvedOverlays: options.unresolvedOverlays ?? [],
  })
}
