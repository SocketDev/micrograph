import { macrographChunks } from './macrograph.js'
import { CHUNK_SIZE } from '../graph/graph-builder.js'

import type { RichSBOMOverlays } from '../overlay/overlay.js'

export type RichSBOMEncoding = 'micrograph' | 'macrograph'

export type RichSBOMExportOptions = {
  readonly encoding: RichSBOMEncoding
  readonly size?: number
}

/** The document of `overlays` in `encoding`, as text in chunks of `size`. */
export function exportRichSBOM<P, Values>(
  overlays: RichSBOMOverlays<P, Values>,
  { encoding, size = CHUNK_SIZE }: RichSBOMExportOptions,
): AsyncGenerator<string> {
  switch (encoding) {
    case 'micrograph':
      return overlays.chunks(size)
    case 'macrograph':
      return macrographChunks(overlays, size)
    default: {
      const unknown: never = encoding
      throw new TypeError(`No encoding ${String(unknown)}`)
    }
  }
}
