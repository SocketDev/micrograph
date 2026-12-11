import { macrographChunks } from './macrograph.js'
import { CHUNK_SIZE } from '../graph/graph-builder.js'

import type { MicroSBOMOverlays } from '../overlay/overlay.js'

export type MicroSBOMEncoding = 'micrograph' | 'macrograph'

export type MicroSBOMExportOptions = {
  readonly encoding: MicroSBOMEncoding
  readonly size?: number
}

/** The document of `overlays` in `encoding`, as text in chunks of `size`. */
export function exportMicroSBOM<P, Values>(
  overlays: MicroSBOMOverlays<P, Values>,
  { encoding, size = CHUNK_SIZE }: MicroSBOMExportOptions,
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
