import { engine } from '../engine/engine.js'

import type { NativeFactDocument } from '../query/graph-query-native.js'

const PIECE = 1 << 20

/** A FactsSBOM document (§1): the facts its producers state, read in the engine. */
export class FactsSBOMDocument {
  constructor(readonly native: NativeFactDocument) {}

  /** How many producers' graphs it holds. */
  get graphs(): number {
    return this.native.graphs()
  }

  /** Its text (§3), in pieces of at most `size` bytes. */
  async *pieces(size = PIECE): AsyncGenerator<Uint8Array> {
    const text = this.native.text(size)
    try {
      for (let piece = await text.next(); piece !== null; piece = await text.next()) {
        yield piece
      }
    } finally {
      text.close()
    }
  }
}

/** `document`'s text (§3). */
export async function exportFactsSBOM(document: FactsSBOMDocument): Promise<string> {
  const decoder = new TextDecoder()
  let text = ''
  for await (const piece of document.pieces()) {
    text += decoder.decode(piece, { stream: true })
  }
  return text + decoder.decode()
}

/** The document a text (§3) states. */
export async function importFactsSBOM(text: string | Uint8Array): Promise<FactsSBOMDocument> {
  const bytes = typeof text === 'string' ? new TextEncoder().encode(text) : text
  return new FactsSBOMDocument(await engine().readFactDocument(bytes))
}

/** The document stating every fact `documents` state (§6). */
export async function composeFactsSBOM(documents: readonly FactsSBOMDocument[]): Promise<FactsSBOMDocument> {
  return new FactsSBOMDocument(await engine().composeFactDocuments(documents.map((document) => document.native)))
}
