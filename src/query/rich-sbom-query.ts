import { RICH_SBOM_SPEC } from '../format/document.js'
import { GraphQueryEngine } from './graph-query.js'
import { graphQueryRecords } from './graph-query-model.js'

import type { RichSBOMOverlays } from '../overlay/overlay.js'

/** The overlay whose packages the host could not resolve. */
export const RICH_SBOM_UNKNOWN_OVERLAY = 'socket.unknown'

/** A query engine over a Rich SBOM and its overlays. */
export function richSBOMQueryEngine<P, Values>(
  doc: readonly unknown[],
  overlays: RichSBOMOverlays<P, Values>,
): GraphQueryEngine {
  return new GraphQueryEngine(
    RICH_SBOM_SPEC,
    graphQueryRecords(RICH_SBOM_SPEC, doc),
    { overlays, unresolvedOverlays: [RICH_SBOM_UNKNOWN_OVERLAY] },
  )
}
