import { RichSBOMOverlays } from '@socketsecurity/micrograph/overlay'
import { RICH_SBOM_OVERLAYS } from '@socketsecurity/micrograph/overlay-registry'
import { RichSBOMStore } from '@socketsecurity/micrograph/store'

export async function build() {
  const store = new RichSBOMStore((id: string) => id)
  const alpha = store.add({ kind: 'package', id: 'alpha@1.0.0' })
  const beta = store.add({ kind: 'package', id: 'beta@2.0.0' })
  const batch = store.batch()
  const usesAlpha = batch.reserve()
  const usesBeta = batch.reserve()
  batch.define(usesAlpha, {
    kind: 'dependency',
    package: alpha,
    dependsOn: [usesBeta],
  })
  batch.define(usesBeta, {
    kind: 'dependency',
    package: beta,
    dependsOn: [usesAlpha],
  })
  const main = batch.add({
    kind: 'dependencyGroup',
    name: 'main',
    direct: [usesAlpha],
  })
  const project = batch.add({
    kind: 'member',
    key: '.',
    dependencyGroups: [main],
  })
  const workspace = batch.add({
    kind: 'workspace',
    root: project,
    members: [project],
  })
  batch.add({ kind: 'producer', tool: 'example-tool', workspaces: [workspace] })
  await batch.commit()
  return new RichSBOMOverlays(store, RICH_SBOM_OVERLAYS)
}
