import { MicroSBOMOverlays } from '@socketsecurity/micrograph/overlay'
import { MICRO_SBOM_OVERLAYS } from '@socketsecurity/micrograph/overlay-registry'
import { MicroSBOMStore } from '@socketsecurity/micrograph/store'

export async function build() {
  const store = new MicroSBOMStore((id: string) => id)
  const alpha = store.add({ kind: 'package', id: 'alpha@1.0.0' })
  const beta = store.add({ kind: 'package', id: 'beta@2.0.0' })
  const gamma1 = store.add({ kind: 'package', id: 'gamma@1.0.0' })
  const gamma2 = store.add({ kind: 'package', id: 'gamma@2.0.0' })
  const usesGamma1 = store.add({ kind: 'dependency', package: gamma1 })
  const betaOnGamma1 = store.add({
    kind: 'dependency',
    package: beta,
    dependsOn: [usesGamma1],
  })
  const usesAlpha = store.add({
    kind: 'dependency',
    package: alpha,
    dependsOn: [betaOnGamma1],
  })
  const usesGamma2 = store.add({ kind: 'dependency', package: gamma2 })
  const betaOnGamma2 = store.add({
    kind: 'dependency',
    package: beta,
    dependsOn: [usesGamma2],
  })
  const toGamma2 = store.add({
    kind: 'replacement',
    from: betaOnGamma1,
    to: betaOnGamma2,
  })
  const main = store.add({
    kind: 'dependencyGroup',
    name: 'main',
    direct: [usesAlpha],
  })
  const libMain = store.add({
    kind: 'dependencyGroup',
    name: 'main',
    direct: [usesAlpha],
    replacements: [toGamma2],
  })
  const app = store.add({
    kind: 'member',
    key: 'app',
    dependencyGroups: [main],
  })
  const cli = store.add({
    kind: 'member',
    key: 'cli',
    dependencyGroups: [main],
  })
  const lib = store.add({
    kind: 'member',
    key: 'lib',
    dependencyGroups: [libMain],
  })
  const workspace = store.add({
    kind: 'workspace',
    root: app,
    members: [app, cli, lib],
  })
  store.add({
    kind: 'producer',
    tool: 'example-tool',
    workspaces: [workspace],
  })
  return new MicroSBOMOverlays(store, MICRO_SBOM_OVERLAYS)
}
