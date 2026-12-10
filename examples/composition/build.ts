import {
  RichSBOMOverlays,
  composeRichSBOMOverlays,
} from '@socketsecurity/micrograph/overlay'
import { RICH_SBOM_OVERLAYS } from '@socketsecurity/micrograph/overlay-registry'
import { RichSBOMStore } from '@socketsecurity/micrograph/store'

import type { RichSBOM } from '@socketsecurity/micrograph/document'

function idOf(id: string): string {
  return id
}

async function recorded(tool: string, direct: string): Promise<RichSBOM> {
  const store = new RichSBOMStore(idOf)
  const gamma = store.add({ kind: 'package', id: 'gamma@3.0.0' })
  const usesGamma = store.add({ kind: 'dependency', package: gamma })
  const uses = store.add({
    kind: 'dependency',
    package: store.add({ kind: 'package', id: direct }),
    dependsOn: [usesGamma],
  })
  const main = store.add({
    kind: 'dependencyGroup',
    name: 'main',
    direct: [uses],
  })
  const project = store.add({
    kind: 'member',
    key: '.',
    dependencyGroups: [main],
  })
  const workspace = store.add({
    kind: 'workspace',
    root: project,
    members: [project],
  })
  const producer = store.add({
    kind: 'producer',
    tool,
    workspaces: [workspace],
  })
  const overlays = new RichSBOMOverlays(store, RICH_SBOM_OVERLAYS)
  overlays.set('producer', [producer], { name: tool, version: '1.0.0' })
  return overlays.document()
}

export async function build() {
  const one = await recorded('tool-one', 'alpha@1.0.0')
  const two = await recorded('tool-two', 'beta@2.0.0')
  return composeRichSBOMOverlays(
    RICH_SBOM_OVERLAYS,
    idOf,
    await RichSBOMOverlays.load(one, idOf, RICH_SBOM_OVERLAYS),
    await RichSBOMOverlays.load(two, idOf, RICH_SBOM_OVERLAYS),
  )
}
