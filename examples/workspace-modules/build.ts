import { MicroSBOMOverlays } from '@socketsecurity/micrograph/overlay'
import { MICRO_SBOM_OVERLAYS } from '@socketsecurity/micrograph/overlay-registry'
import { MicroSBOMStore } from '@socketsecurity/micrograph/store'

export async function build() {
  const store = new MicroSBOMStore((id: string) => id)
  const alpha = store.add({ kind: 'package', id: 'alpha@1.0.0' })
  const beta = store.add({ kind: 'package', id: 'beta@2.0.0' })
  const libPackage = store.add({ kind: 'package', id: 'lib@0.1.0' })
  const usesAlpha = store.add({ kind: 'dependency', package: alpha })
  const usesBeta = store.add({ kind: 'dependency', package: beta })
  const libMain = store.add({
    kind: 'dependencyGroup',
    name: 'main',
    direct: [usesAlpha],
  })
  const lib = store.add({
    kind: 'member',
    key: 'lib',
    package: libPackage,
    dependencyGroups: [libMain],
  })
  const usesLib = store.add({ kind: 'dependency', member: lib, dependsOn: [usesAlpha] })
  const appMain = store.add({
    kind: 'dependencyGroup',
    name: 'main',
    direct: [usesLib, usesBeta],
  })
  const app = store.add({
    kind: 'member',
    key: 'app',
    dependencyGroups: [appMain],
  })
  const workspace = store.add({
    kind: 'workspace',
    root: app,
    members: [app, lib],
  })
  store.add({
    kind: 'producer',
    tool: 'example-tool',
    source: 'workspace.manifest',
    workspaces: [workspace],
  })
  return new MicroSBOMOverlays(store, MICRO_SBOM_OVERLAYS)
}
