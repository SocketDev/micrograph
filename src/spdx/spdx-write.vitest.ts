import { describe, expect, it } from 'vitest'

import { MicroSBOMOverlays } from '../overlay/overlay.js'
import {
  MICRO_SBOM_OVERLAYS,
  defineGraphOverlayRegistry,
} from '../overlay/overlay-registry.js'
import { MicroSBOMStore } from '../store/store.js'
import { SPDX_DOCUMENTS, SPDX_FULL, SPDX_NAMESPACE } from '../testing/test-spdx.js'
import { identity, newStore, reactor } from '../testing/test-utils.js'
import { SPDXError } from './spdx-document.js'
import { spdxDifference } from './spdx-equivalence.js'
import { SPDX_OVERLAYS } from './spdx-overlays.js'
import { addSPDX } from './spdx-read.js'
import { writeSPDX } from './spdx-write.js'

import type { MicroSBOMOverlayValues } from '../overlay/overlay-registry.js'
import type { SPDXOverlayValues } from './spdx-overlays.js'

type Values = MicroSBOMOverlayValues & SPDXOverlayValues

const REGISTRY = defineGraphOverlayRegistry<Values>({
  ...MICRO_SBOM_OVERLAYS,
  ...SPDX_OVERLAYS,
})

function emptyOverlays() {
  return new MicroSBOMOverlays(new MicroSBOMStore(identity), REGISTRY)
}

async function reloaded(overlays: MicroSBOMOverlays<string, Values>) {
  const loaded = await MicroSBOMOverlays.load(
    JSON.parse(JSON.stringify(await overlays.document())),
    identity,
    REGISTRY,
  )
  const [producer] = (await loaded.store.numbering()).table('producer')
  if (producer === undefined) {
    throw new Error('No producer')
  }
  return { overlays: loaded, producer }
}

const id = (name: string) => `${SPDX_NAMESPACE}#SPDXRef-${name}`
const DOCUMENT = { spdxVersion: 'SPDX-2.3', SPDXID: 'SPDXRef-DOCUMENT', documentNamespace: SPDX_NAMESPACE }

function rooted(store: MicroSBOMStore<string>, direct: readonly number[], unreached: readonly number[] = []) {
  const root = store.add({ kind: 'package', id: id('root') })
  const group = store.add({ kind: 'dependencyGroup', name: 'dependencies', direct: [...direct] })
  const member = store.add({ kind: 'member', key: id('root'), package: root, dependencyGroups: [group] })
  return store.add({ kind: 'workspace', root: member, members: [member], unreached: [...unreached] })
}

describe('writeSPDX', () => {
  it('writes back a document equivalent to the one read, held or loaded', async () => {
    for (const [name, json] of SPDX_DOCUMENTS) {
      const overlays = emptyOverlays()
      const producer = await addSPDX(overlays, json)
      expect([name, spdxDifference(json, await writeSPDX(overlays, producer))]).toEqual([name, undefined])
      const loaded = await reloaded(overlays)
      expect([name, spdxDifference(json, await writeSPDX(loaded.overlays, loaded.producer))]).toEqual([
        name,
        undefined,
      ])
    }
  })

  it('writes each relationship as it was stated, repeats included', async () => {
    const overlays = emptyOverlays()
    const written = await writeSPDX(overlays, await addSPDX(overlays, SPDX_FULL))
    expect(written['relationships']).toContainEqual({
      spdxElementId: 'SPDXRef-beta',
      relationshipType: 'DEV_DEPENDENCY_OF',
      relatedSpdxElement: 'SPDXRef-app',
      comment: 'Only to develop it.',
    })
    const relationships = written['relationships']
    expect(Array.isArray(relationships) ? relationships.length : 0).toBe(22)
  })

  it('refuses a producer not read from an SPDX document', async () => {
    const { store, producer } = reactor(newStore())
    const overlays = new MicroSBOMOverlays(store, REGISTRY)
    await expect(writeSPDX(overlays, producer)).rejects.toEqual(
      new SPDXError('notRead', `Producer ${producer} was not read from an SPDX document`),
    )
  })

  describe('refuses a graph the stated relationships do not give', () => {
    type Graph = (overlays: MicroSBOMOverlays<string, Values>, producerOf: (workspace: number) => number) => void
    const pkg = { name: 'x', downloadLocation: 'NOASSERTION' }
    const describes = { spdxElementId: 'SPDXRef-DOCUMENT', relationshipType: 'DESCRIBES', relatedSpdxElement: 'SPDXRef-root' }
    const written = (graph: Graph) => {
      const overlays = emptyOverlays()
      let producer = -1
      graph(overlays, workspace => {
        producer = overlays.store.add({ kind: 'producer', tool: 'spdx', workspaces: [workspace] })
        overlays.set('spdx.document', [producer], DOCUMENT)
        const root = overlays.store.add({ kind: 'package', id: id('root') })
        overlays.set('spdx.package', [producer, root], pkg)
        return producer
      })
      if (overlays.get('spdx.relationships', [producer]) === undefined) {
        overlays.set('spdx.relationships', [producer], [describes])
      }
      return writeSPDX(overlays, producer)
    }
    it('but writes one they do', async () => {
      await expect(written((overlays, producerOf) => producerOf(rooted(overlays.store, [])))).resolves.toBeDefined()
    })
    const CASES: readonly (readonly [string, Graph])[] = [
      ['a dependency no relationship states', (overlays, producerOf) => {
        const two = overlays.store.add({ kind: 'package', id: id('two') })
        const dependency = overlays.store.add({ kind: 'dependency', package: two })
        const producer = producerOf(rooted(overlays.store, [dependency]))
        overlays.set('spdx.package', [producer, two], pkg)
      }],
      ['an unresolved dependency no NOASSERTION states', (overlays, producerOf) => {
        const two = overlays.store.add({ kind: 'package', id: id('two') })
        const dependency = overlays.store.add({ kind: 'dependency', package: two, unresolved: true })
        const producer = producerOf(rooted(overlays.store, [], [dependency]))
        overlays.set('spdx.package', [producer, two], pkg)
      }],
      ['a dependency of more than it lists, which SPDX 2.3 cannot state', (overlays, producerOf) => {
        const two = overlays.store.add({ kind: 'package', id: id('two') })
        const dependency = overlays.store.add({ kind: 'dependency', package: two, unresolved: true, incomplete: true })
        const producer = producerOf(rooted(overlays.store, [], [dependency]))
        overlays.set('spdx.package', [producer, two], pkg)
        overlays.set('spdx.dependencies', [producer, two], [
          { spdxElementId: 'SPDXRef-two', relationshipType: 'DEPENDS_ON', relatedSpdxElement: 'NOASSERTION' },
        ])
      }],
      ['a package of another namespace', (overlays, producerOf) => {
        const two = overlays.store.add({ kind: 'package', id: 'https://example.com/other#SPDXRef-two' })
        const dependency = overlays.store.add({ kind: 'dependency', package: two })
        producerOf(rooted(overlays.store, [], [dependency]))
      }],
      ['a package with no spdx.package value', (overlays, producerOf) => {
        const two = overlays.store.add({ kind: 'package', id: id('two') })
        const dependency = overlays.store.add({ kind: 'dependency', package: two })
        producerOf(rooted(overlays.store, [], [dependency]))
      }],
      ['a relationship stating an edge the graph lacks', (overlays, producerOf) => {
        const two = overlays.store.add({ kind: 'package', id: id('two') })
        const dependency = overlays.store.add({ kind: 'dependency', package: two })
        const producer = producerOf(rooted(overlays.store, [], [dependency]))
        overlays.set('spdx.package', [producer, two], pkg)
        overlays.set('spdx.relationships', [producer], [
          describes,
          { spdxElementId: 'SPDXRef-root', relationshipType: 'DEPENDS_ON', relatedSpdxElement: 'SPDXRef-two' },
        ])
      }],
      ['package values for a package outside the graph', (overlays, producerOf) => {
        const two = overlays.store.add({ kind: 'package', id: id('two') })
        const producer = producerOf(rooted(overlays.store, []))
        overlays.set('spdx.package', [producer, two], pkg)
      }],
    ]
    it.each(CASES)('%s', async (_, graph) => {
      await expect(written(graph)).rejects.toHaveProperty('rule', 'unwritable')
    })
  })
})
