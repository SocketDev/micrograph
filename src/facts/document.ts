import { engine } from '../engine/engine.js'
import { graphTextBytes } from '../graph/graph-builder.js'
import { GraphRecordError, engineCall, engineCallNow, engineError } from '../graph/graph-errors.js'

import type { NativeFactDocument } from '../query/graph-query-native.js'
import type { MicroSBOMNamedTypeDeclaration, MicroSBOMPredicateDeclaration } from './builder.js'
import type { FactTerm } from './query.js'

/** A declaration in the writer's form, by its name. */
export type MicroSBOMDeclarationEntry = readonly [name: string, declaration: MicroSBOMPredicateDeclaration | MicroSBOMNamedTypeDeclaration]

/** A workspace whose dependencies are not in lockfile form (W13). */
export type MicroSBOMFormBreak = { readonly graph: number; readonly workspace: number; readonly detail: string }

/** A check's budgets, as a run's (§8). */
export type MicroSBOMCheckOptions = { readonly budget?: number; readonly timeLimitMs?: number; readonly memoryLimit?: number }

const PIECE = 1 << 20

/** A MicroSBOM document (§1): the facts its producers state, read in the engine. */
export class MicroSBOMDocument {
  constructor(readonly native: NativeFactDocument) {}

  /** How many producers' graphs it holds. */
  get graphs(): number {
    return this.native.graphs()
  }

  /** How many words it holds; answers name a word by its index. */
  get words(): number {
    return this.native.words()
  }

  /** The text of word `index`. */
  word(index: number): string {
    if (!Number.isInteger(index) || index < 0 || index >= this.words) {
      throw new RangeError(`No word ${index} of the document's ${this.words}`)
    }
    return this.native.word(index)
  }

  /** The index of the word `text`, if it holds that word. */
  wordOf(text: string): FactTerm<'word'> | undefined {
    return this.native.wordOf(text) ?? undefined
  }

  /** The predicates and named types its host declares (§8), its predicates first, in order. */
  declarations(): readonly MicroSBOMDeclarationEntry[] {
    try {
      return JSON.parse(this.native.declarations())
    } catch (error) {
      throw rethrown(error)
    }
  }

  /** Its micrograph text (§3), in pieces of at most `size` bytes. */
  async *pieces(size = PIECE): AsyncGenerator<Uint8Array> {
    const text = engineCallNow(() => this.native.text(size))
    const next = () => engineCall(() => text.next())
    try {
      for (let piece = await next(); piece !== null; piece = await next()) {
        yield piece
      }
    } finally {
      text.close()
    }
  }
}

/** `document`'s micrograph text (§3). */
export async function exportMicroSBOM(document: MicroSBOMDocument): Promise<string> {
  const decoder = new TextDecoder()
  let text = ''
  for await (const piece of document.pieces()) {
    text += decoder.decode(piece, { stream: true })
  }
  return text + decoder.decode()
}

/** The document a micrograph's text (§3) states. */
export async function importMicroSBOM(text: string | Uint8Array): Promise<MicroSBOMDocument> {
  const bytes = graphTextBytes(text)
  return new MicroSBOMDocument(await engineCall(() => engine().readFactDocument(bytes)))
}

/** The document stating every fact `documents` state (§6). */
export async function composeMicroSBOM(documents: readonly MicroSBOMDocument[]): Promise<MicroSBOMDocument> {
  return new MicroSBOMDocument(await engineCall(() => engine().composeFactDocuments(documents.map((document) => document.native))))
}

/** The workspaces of `document` whose dependencies are not in lockfile form (W13); costs the size of every group's tree. */
export async function lockfileFormBreaks(
  document: MicroSBOMDocument,
  { budget, timeLimitMs, memoryLimit }: MicroSBOMCheckOptions = {},
): Promise<readonly MicroSBOMFormBreak[]> {
  const written = (value: number | undefined) => (value === undefined || Number.isFinite(value) ? value : String(value))
  const options = JSON.stringify({ budget: written(budget), timeLimitMs: written(timeLimitMs), memoryLimit: written(memoryLimit) })
  try {
    return await engine().factFormBreaks(document.native, options)
  } catch (error) {
    throw rethrown(error)
  }
}

function rethrown(error: unknown): unknown {
  return engineError(error, (rule, message) => new GraphRecordError(rule, message))
}
