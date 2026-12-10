import { sortedUniq } from '../util/arrays.js'
import { canonicalJson } from '../util/canonical-json.js'
import { ONLY, GraphSubjectSetBuilder } from './graph-query-subjects.js'

import type { GraphQueryWork } from './graph-query-model.js'
import type {
  GraphSubjectSet,
  GraphSubjectSpace,
} from './graph-query-subjects.js'

export type GraphOverlayPredicate =
  | { readonly test: 'eq'; readonly value: unknown }
  | { readonly test: 'exists' }

/**
 * A document's overlays as the engine reads them: each one's subject kind,
 * and the canonical text of every value each subject holds, by position.
 * `revision` changes whenever a value does.
 */
export type GraphOverlayView = {
  readonly revision: number
  subjectOf(name: string): string | undefined
  forEachText(
    name: string,
    visit: (positions: readonly number[], text: string) => void,
  ): Promise<void>
}

type Cell = { a: number; b: number; list: number[] }

type ValueIndex = {
  readonly revision: number
  readonly kind: string
  readonly byText: Map<string, Map<number, Cell>>
  readonly sets: Map<string, GraphSubjectSet>
}

const EXISTS = '\u0000exists'

export function cellOfPath(
  space: GraphSubjectSpace,
  kind: string,
  path: readonly number[],
): { a: number; b: number; prefix: number[] } {
  const { at, paired } = space.shape(kind)
  return {
    a: path[at] ?? -1,
    b: paired ? (path[at + 1] ?? -1) : -1,
    prefix: path.slice(0, at),
  }
}

/** Inverted per overlay on first use, and again once the overlays change. */
export class GraphOverlayIndex {
  private readonly indexes = new Map<string, ValueIndex>()

  constructor(
    readonly space: GraphSubjectSpace,
    readonly source: GraphOverlayView,
  ) {}

  kindOf(name: string): string | undefined {
    return this.source.subjectOf(name)
  }

  private async index(name: string, work: GraphQueryWork): Promise<ValueIndex> {
    const { revision } = this.source
    const known = this.indexes.get(name)
    if (known?.revision === revision) {
      return known
    }
    const kind = this.kindOf(name)
    if (kind === undefined) {
      throw new Error(`No overlay ${name} names subjects`)
    }
    const byText = new Map<string, Map<number, Cell>>()
    const record = (text: string, a: number, b: number, index: number) => {
      let cells = byText.get(text)
      if (!cells) {
        cells = new Map()
        byText.set(text, cells)
      }
      const key = this.space.key(kind, a, b)
      let cell = cells.get(key)
      if (!cell) {
        cell = { a, b, list: [] }
        cells.set(key, cell)
      }
      cell.list.push(index)
    }
    await this.source.forEachText(name, (path, text) => {
      const { a, b, prefix } = cellOfPath(this.space, kind, path)
      const index = this.space.prefixIndex(kind, a, prefix)
      record(text, a, b, index)
      record(EXISTS, a, b, index)
    })
    let values = byText.size
    for (const cells of byText.values()) {
      for (const { list } of cells.values()) {
        values += 3 + list.length
      }
    }
    work.hold(values)
    const built = { revision, kind, byText, sets: new Map() }
    this.indexes.set(name, built)
    return built
  }

  /** The subjects of the overlay's own kind its predicate holds for. */
  async matching(
    name: string,
    predicate: GraphOverlayPredicate,
    work: GraphQueryWork,
  ): Promise<GraphSubjectSet> {
    const index = await this.index(name, work)
    const text =
      predicate.test === 'exists' ? EXISTS : canonicalJson(predicate.value)
    const known = index.sets.get(text)
    if (known) {
      return known
    }
    const out = new GraphSubjectSetBuilder(this.space, index.kind)
    let values = 0
    for (const { a, b, list } of index.byText.get(text)?.values() ?? []) {
      const prefixes = sortedUniq(list)
      out.add(a, b, ONLY, prefixes)
      values += 2 + prefixes.length
    }
    work.hold(values)
    const set = out.done()
    index.sets.set(text, set)
    return set
  }
}
