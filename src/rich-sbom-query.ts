import { RICH_SBOM_SPEC } from './document.js'
import { GraphQueryEngine } from './graph-query.js'
import { graphQueryRecords } from './graph-query-model.js'
import { isRichSBOMBodySpec, isRichSBOMOverlayName } from './overlay-registry.js'

import type { GraphOverlayEntry, GraphOverlaySource } from './graph-query-overlays.js'
import type { RichSBOMOverlays } from './overlay.js'

/** The overlay whose packages the host could not resolve. */
export const RICH_SBOM_UNKNOWN_OVERLAY = 'socket.unknown'

/** A Rich SBOM's overlays as the query engine reads them, by position. */
export async function richSBOMOverlaySource<P, Values>(
  overlays: RichSBOMOverlays<P, Values>,
): Promise<GraphOverlaySource> {
  const numbering = await overlays.store.numbering()
  const { registry } = overlays
  const specOf = (name: string) => {
    if (!isRichSBOMOverlayName(registry, name)) {
      return undefined
    }
    const spec = registry[name]
    if (isRichSBOMBodySpec(spec)) {
      return undefined
    }
    return { name, subject: spec.subject, repeatable: spec.repeatable }
  }
  return {
    get revision() {
      return overlays.revision
    },
    subjectOf: name => specOf(name)?.subject,
    *entries(name): Generator<GraphOverlayEntry> {
      const found = specOf(name)
      if (!found) {
        return
      }
      for (const nodes of overlays.subjects(found.name)) {
        yield {
          path: nodes.map(node => numbering.position(node)),
          values: found.repeatable
            ? overlays.all(found.name, nodes)
            : [overlays.get(found.name, nodes)],
        }
      }
    },
  }
}

/**
 * A query engine over a Rich SBOM and its overlays; the walk nodes naming a
 * package the unknown overlay holds count as unresolved, beside the spec's
 * own flag.
 */
export async function richSBOMQueryEngine<P, Values>(
  doc: readonly unknown[],
  overlays: RichSBOMOverlays<P, Values>,
): Promise<GraphQueryEngine> {
  const source = await richSBOMOverlaySource(overlays)
  const unknown = async () => {
    const packages: number[] = []
    if (source.subjectOf(RICH_SBOM_UNKNOWN_OVERLAY) === 'package') {
      for await (const { path } of source.entries(RICH_SBOM_UNKNOWN_OVERLAY)) {
        packages.push(path[0] ?? -1)
      }
    }
    return packages.sort((a, b) => a - b)
  }
  return new GraphQueryEngine(RICH_SBOM_SPEC, graphQueryRecords(RICH_SBOM_SPEC, doc), {
    overlays: source,
    unresolved: async model => model.naming(await unknown()),
  })
}
