import { FactsSBOMOverlays } from '@socketsecurity/facts/overlay'
import { FACTS_SBOM_OVERLAY_DECLARATIONS, defineGraphOverlayRegistry } from '@socketsecurity/facts/overlay-registry'
import { FactsSBOMStore } from '@socketsecurity/facts/store'

const REGISTRY = defineGraphOverlayRegistry({
  ...FACTS_SBOM_OVERLAY_DECLARATIONS,
  'example.optional': {
    subject: 'use',
    repeatable: false,
    value: { type: 'true' },
  },
})

export async function build() {
  const store = new FactsSBOMStore((id: string) => id)
  const alpha = store.add({ kind: 'package', id: 'alpha@1.0.0' })
  const checker = store.add({ kind: 'package', id: 'checker@4.0.0' })
  const usesAlpha = store.add({ kind: 'dependency', package: alpha })
  const usesChecker = store.add({
    kind: 'dependency',
    package: checker,
    dependsOn: [usesAlpha],
  })
  const main = store.add({
    kind: 'dependencyGroup',
    name: 'main',
    direct: [usesAlpha],
  })
  const test = store.add({
    kind: 'dependencyGroup',
    name: 'test',
    direct: [usesChecker],
  })
  const project = store.add({
    kind: 'member',
    key: '.',
    dependencyGroups: [main, test],
  })
  const workspace = store.add({
    kind: 'workspace',
    root: project,
    members: [project],
  })
  const producer = store.add({
    kind: 'producer',
    tool: 'example-tool',
    workspaces: [workspace],
  })
  const overlays = new FactsSBOMOverlays(store, REGISTRY)
  overlays.set(
    'example.optional',
    [producer, workspace, project, test, usesAlpha],
    true,
  )
  return overlays
}
