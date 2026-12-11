import { canonicalJson } from '../util/canonical-json.js'
import {
  RECORD_CHUNK,
  RECORD_DECLARATION,
  RECORD_SCOPED,
  classifyGraphRecords,
} from '../format/core-rules.js'
import { bindGraphExtensions } from './graph-extensions.js'
import {
  GraphRecordError,
  graphCoreProblems,
  graphExtensionProblems,
} from './graph-validate.js'

import type { GraphExtension } from './graph-extensions.js'
import type { GraphRecord } from './graph-records.js'
import type { GraphSpec } from './graph-spec.js'
import type { GraphOverlayNumbering, GraphOverlayStore } from '../overlay/overlay.js'

const NO_TARGETS: readonly number[] = []

/**
 * The graph records of a document of any spec, as read: each node is its
 * position, and the records before the first declaration or overlay are
 * written back as they were.
 */
export class GraphDocumentStore implements GraphOverlayStore {
  private constructor(
    readonly spec: GraphSpec,
    private readonly doc: readonly unknown[],
    private readonly nodes: readonly (GraphRecord | undefined)[],
    private readonly tables: readonly (readonly number[])[],
    readonly size: number,
  ) {}

  /**
   * Throws a `GraphTextError` for text that is not I-JSON or nests past
   * `GRAPH_MAX_DEPTH`, else a `GraphRecordError` for the first rule the
   * document breaks.
   */
  static async read(
    spec: GraphSpec,
    doc: readonly unknown[],
    extensions: readonly GraphExtension[] = [],
  ): Promise<GraphDocumentStore> {
    const { problems, graph } = await graphCoreProblems(spec, doc)
    const [first] = graph
      ? await graphExtensionProblems(
          bindGraphExtensions(spec, extensions),
          graph,
          () => undefined,
        )
      : problems
    if (first || !graph) {
      const rule = first?.rule ?? spec.rules.record
      const at = first?.at === undefined ? '' : `record ${first.at}: `
      throw new GraphRecordError(rule, `${rule}: ${at}${first?.detail}`)
    }
    const { codes } = classifyGraphRecords(doc, spec)
    const end = codes.findIndex(
      code =>
        code === RECORD_DECLARATION ||
        code === RECORD_CHUNK ||
        code === RECORD_SCOPED,
    )
    return new GraphDocumentStore(
      spec,
      doc,
      graph.records,
      spec.kinds.map(kind => graph.ofKind(kind.index)),
      end === -1 ? doc.length : end,
    )
  }

  kindOf(node: number): string {
    return this.nodes[node]?.kind.name ?? ''
  }

  kindIndexOf(node: number): number {
    return this.nodes[node]?.kind.index ?? -1
  }

  targetsOf(node: number, slot: number): readonly number[] {
    return this.nodes[node]?.lists[slot] ?? NO_TARGETS
  }

  numbering(): Promise<GraphOverlayNumbering> {
    const { size, nodes, tables } = this
    const nodeAt = (position: number) =>
      Number.isInteger(position) && position < size && nodes[position]
        ? position
        : undefined
    const node = (position: number) => {
      const found = nodeAt(position)
      if (found === undefined) {
        throw new Error(`No node at ${position}`)
      }
      return found
    }
    return Promise.resolve({
      end: size,
      nodeAt,
      node,
      position: node,
      positionsOf: (of, positions) => {
        for (let at = 0; at < of.length; at++) {
          const found = nodeAt(of[at] ?? -1)
          if (found === undefined) {
            return false
          }
          positions[at] = found
        }
        return true
      },
      tableOf: kind => tables[kind] ?? NO_TARGETS,
    })
  }

  documentNumbering(): Promise<GraphOverlayNumbering> {
    return this.numbering()
  }

  async *records(): AsyncGenerator<string> {
    for (let at = 0; at < this.size; at++) {
      yield canonicalJson(this.doc[at])
    }
  }

  refuse(rule: string, message: string): never {
    throw new GraphRecordError(rule, message)
  }
}
