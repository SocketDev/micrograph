import { FactsSBOMOverlays } from '@socketsecurity/facts/overlay'
import {
  FACTS_SBOM_OVERLAY_DECLARATIONS,
  defineGraphOverlayRegistry,
} from '@socketsecurity/facts/overlay-registry'
import { graphTypeDeclaration } from '@socketsecurity/facts/overlay-type-declarations'
import { FactsSBOMStore } from '@socketsecurity/facts/store'

const ADVISORY = graphTypeDeclaration({
  type: 'object',
  properties: { id: { type: 'string' }, summary: { type: 'string' } },
  required: ['id', 'summary'],
})

const REGISTRY = defineGraphOverlayRegistry({
  ...FACTS_SBOM_OVERLAY_DECLARATIONS,
  'example.advisory': { shared: true, value: ADVISORY },
  'example.affects': {
    subject: 'package',
    repeatable: true,
    value: { type: 'shared', name: 'example.advisory', value: ADVISORY },
  },
})

const FLAW_IN_ALPHA_1 = { id: 'EX-1', summary: 'A flaw in alpha before 1.2' }
const FLAW_IN_BETA = { id: 'EX-2', summary: 'A flaw in beta 2' }

export async function build() {
  const store = new FactsSBOMStore((id: string) => id)
  const alpha10 = store.add({ kind: 'package', id: 'alpha@1.0.0' })
  const alpha11 = store.add({ kind: 'package', id: 'alpha@1.1.0' })
  const beta = store.add({ kind: 'package', id: 'beta@2.0.0' })
  const usesAlpha10 = store.add({ kind: 'dependency', package: alpha10 })
  const usesAlpha11 = store.add({ kind: 'dependency', package: alpha11 })
  const usesBeta = store.add({
    kind: 'dependency',
    package: beta,
    dependsOn: [usesAlpha10],
  })
  const main = store.add({
    kind: 'dependencyGroup',
    name: 'main',
    direct: [usesAlpha11, usesBeta],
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
  store.add({ kind: 'producer', tool: 'example-tool', workspaces: [workspace] })
  const overlays = new FactsSBOMOverlays(store, REGISTRY)
  overlays.set('example.affects', [alpha10], FLAW_IN_ALPHA_1)
  overlays.set('example.affects', [alpha11], FLAW_IN_ALPHA_1)
  overlays.set('example.affects', [beta], FLAW_IN_BETA)
  return overlays
}
