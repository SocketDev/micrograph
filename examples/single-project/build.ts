import { MicroSBOMOverlays } from '@socketsecurity/micrograph/overlay'
import { MICRO_SBOM_OVERLAYS } from '@socketsecurity/micrograph/overlay-registry'
import { MicroSBOMStore } from '@socketsecurity/micrograph/store'

export async function build() {
  const store = new MicroSBOMStore((id: string) => id)
  const alpha = store.add({ kind: 'package', id: 'alpha@1.0.0' })
  const beta = store.add({ kind: 'package', id: 'beta@2.0.0' })
  const gamma = store.add({ kind: 'package', id: 'gamma@3.0.0' })
  const usesGamma = store.add({ kind: 'dependency', package: gamma })
  const usesAlpha = store.add({
    kind: 'dependency',
    package: alpha,
    dependsOn: [usesGamma],
  })
  const usesBeta = store.add({
    kind: 'dependency',
    package: beta,
    dependsOn: [usesGamma],
  })
  const main = store.add({
    kind: 'dependencyGroup',
    name: 'main',
    direct: [usesAlpha, usesBeta],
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
    tool: 'example-tool',
    source: 'project.manifest',
    workspaces: [workspace],
  })
  const overlays = new MicroSBOMOverlays(store, MICRO_SBOM_OVERLAYS)
  overlays.set('definedAt', [producer, workspace, project], {
    file: 'project.manifest',
  })
  return overlays
}
