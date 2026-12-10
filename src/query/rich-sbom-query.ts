import { RICH_SBOM_SPEC } from '../format/document.js'
import { GraphQueryEngine } from './graph-query.js'
import { graphQueryRecords } from './graph-query-model.js'

import type { RichSBOMOverlays } from '../overlay/overlay.js'
import type { GraphQueryNative } from './graph-query-native.js'

export type RichSBOMQueryOptions = {
  /** Overlays whose packages may hide dependencies the document does not state. */
  readonly unresolvedOverlays?: readonly string[]
  readonly native?: GraphQueryNative
}

/** A query engine over a Rich SBOM and its overlays. */
export function richSBOMQueryEngine<P, Values>(
  doc: readonly unknown[],
  overlays: RichSBOMOverlays<P, Values>,
  options: RichSBOMQueryOptions = {},
): GraphQueryEngine {
  return new GraphQueryEngine(
    RICH_SBOM_SPEC,
    graphQueryRecords(RICH_SBOM_SPEC, doc),
    {
      overlays,
      unresolvedOverlays: options.unresolvedOverlays ?? [],
      ...(options.native ? { native: options.native } : {}),
    },
  )
}
