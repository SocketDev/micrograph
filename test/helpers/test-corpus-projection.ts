import { MicroSBOMOverlays } from '../../src/overlay/overlay.js'
import { MICRO_SBOM_OVERLAYS } from '../../src/overlay/overlay-registry.js'
import { projectSBOMs } from '../../src/projection/sbom-projection.js'
import { compareCodeUnits } from '../../src/util/canonical-json.js'
import { identity } from './test-utils.js'

import type { Generated } from './test-corpus-format.js'

type Named = readonly ['package' | 'member', string]

function byName(a: Named, b: Named): number {
  if (a[0] !== b[0]) {
    return a[0] === 'package' ? -1 : 1
  }
  return compareCodeUnits(a[1], b[1])
}

async function projectionsOf(text: string): Promise<unknown[]> {
  const overlays = await MicroSBOMOverlays.load(text, identity, MICRO_SBOM_OVERLAYS)
  const { store } = overlays
  const numbering = await store.numbering()
  const producers = numbering.table('producer')
  const workspaces = numbering.table('workspace')
  const name = (node: number): Named => {
    const stored = store.readStored(node)
    if (stored.kind === 'package') {
      return ['package', stored.id]
    }
    if (stored.kind === 'member') {
      return ['member', stored.key]
    }
    throw new Error(`Node ${node} is no record`)
  }
  const found: unknown[] = []
  for (const [producer, node] of producers.entries()) {
    for (const { workspace, records } of await projectSBOMs(overlays, node)) {
      const named = records
        .map(record => ({
          record: name(record.node),
          dependsOn: record.dependsOn === undefined ? null : Array.from(record.dependsOn, name).sort(byName),
          completeness: record.completeness,
          files: Array.from(record.files).sort(),
        }))
        .sort((a, b) => byName(a.record, b.record))
      found.push({ producer, workspace: workspaces.indexOf(workspace), records: named })
    }
  }
  return found
}

/** §7's projection of each workspace of every corpus micrograph, as `projectSBOMs` gives it. */
export async function projectionCorpusFiles(files: readonly Generated[]): Promise<Generated[]> {
  const lines: string[] = []
  for (const { path, text } of files) {
    const projected = path.startsWith('documents/') ? !path.startsWith('documents/atlas') : path.startsWith('format/micrographs/')
    if (projected && path.endsWith('.json')) {
      lines.push(JSON.stringify({ document: path, from: 'snapshot', expected: await projectionsOf(text) }))
    }
  }
  return [{ path: 'format/projection.jsonl', text: `${lines.join('\n')}\n` }]
}
