import { CHUNK_SIZE } from '../graph/graph-builder.js'

import type { FactsSBOMOverlays } from '../overlay/overlay.js'

export type FactsSBOMEncoding = 'text' | 'readable'

export type FactsSBOMExportOptions = {
  readonly encoding: FactsSBOMEncoding
  readonly size?: number
}

/** The document of `overlays` in `encoding`, as text in chunks of `size`. */
export function exportFactsSBOM<P, Values>(
  overlays: FactsSBOMOverlays<P, Values>,
  { encoding, size = CHUNK_SIZE }: FactsSBOMExportOptions,
): AsyncGenerator<string> {
  switch (encoding) {
    case 'text':
      return overlays.chunks(size)
    case 'readable':
      return overlays.readableChunks(size)
    default: {
      const unknown: never = encoding
      throw new TypeError(`No encoding ${String(unknown)}`)
    }
  }
}
