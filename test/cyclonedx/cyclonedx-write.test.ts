import { describe, expect, it } from 'vitest'

import { FactsSBOMOverlays } from '../../src/overlay/overlay.js'
import {
  FACTS_SBOM_OVERLAY_DECLARATIONS,
  defineGraphOverlayRegistry,
} from '../../src/overlay/overlay-registry.js'
import { FactsSBOMStore } from '../../src/store/store.js'
import {
  CYCLONEDX_DOCUMENTS,
  CYCLONEDX_FULL,
} from '../helpers/test-cyclonedx.js'
import { identity, newStore, reactor } from '../helpers/test-utils.js'
import { CycloneDXError } from '../../src/cyclonedx/cyclonedx-bom.js'
import { cycloneDXDifference } from '../../src/cyclonedx/cyclonedx-equivalence.js'
import { CYCLONEDX_OVERLAY_DECLARATIONS } from '../../src/cyclonedx/cyclonedx-overlays.js'
import { addCycloneDX } from '../../src/cyclonedx/cyclonedx-read.js'
import { writeCycloneDX } from '../../src/cyclonedx/cyclonedx-write.js'

import type { FactsSBOMListFlags } from '../../src/format/document.js'
import type { GraphOverlayValues } from '../../src/overlay/overlay-registry.js'

type Values = GraphOverlayValues<typeof REGISTRY>

const REGISTRY = defineGraphOverlayRegistry({
  ...FACTS_SBOM_OVERLAY_DECLARATIONS,
  ...CYCLONEDX_OVERLAY_DECLARATIONS,
})

function emptyOverlays() {
  return new FactsSBOMOverlays(new FactsSBOMStore(identity), REGISTRY)
}

async function read(json: unknown) {
  const overlays = emptyOverlays()
  const producer = await addCycloneDX(overlays, json)
  return { overlays, producer }
}

async function reloaded(overlays: FactsSBOMOverlays<string, Values>) {
  const loaded = await FactsSBOMOverlays.load(
    JSON.stringify(await overlays.document()),
    identity,
    REGISTRY,
  )
  const [producer] = (await loaded.store.numbering()).table('producer')
  if (producer === undefined) {
    throw new Error('No producer')
  }
  return { overlays: loaded, producer }
}

describe('writeCycloneDX', () => {
  it('writes back a BOM equivalent to the one read, held or loaded', async () => {
    for (const [name, json] of CYCLONEDX_DOCUMENTS) {
      const { overlays, producer } = await read(json)
      expect([name, cycloneDXDifference(json, await writeCycloneDX(overlays, producer))]).toEqual([
        name,
        undefined,
      ])
      const loaded = await reloaded(overlays)
      expect([
        name,
        cycloneDXDifference(json, await writeCycloneDX(loaded.overlays, loaded.producer)),
      ]).toEqual([name, undefined])
    }
  })

  it('writes a BOM that reads as the same document', async () => {
    for (const [, json] of CYCLONEDX_DOCUMENTS) {
      const { overlays, producer } = await read(json)
      const again = await read(await writeCycloneDX(overlays, producer))
      expect(JSON.stringify(await again.overlays.document())).toBe(
        JSON.stringify(await overlays.document()),
      )
    }
  })

  it('writes components and entries by bom-ref, members in the schema’s order', async () => {
    const { overlays, producer } = await read(CYCLONEDX_FULL)
    const written = await writeCycloneDX(overlays, producer)
    expect(Object.keys(written)).toEqual([
      '$schema',
      'bomFormat',
      'specVersion',
      'serialNumber',
      'version',
      'metadata',
      'components',
      'services',
      'externalReferences',
      'dependencies',
      'compositions',
      'vulnerabilities',
      'annotations',
      'properties',
    ])
    const components = written['components']
    const refs = Array.isArray(components)
      ? components.map(component =>
          typeof component === 'object' && component && !Array.isArray(component)
            ? component['bom-ref']
            : undefined,
        )
      : []
    expect(refs).toEqual([
      'eta',
      'iota',
      'kappa',
      'pkg:npm/alpha@1.0.0',
      'pkg:npm/beta@2.0.0',
      'pkg:npm/epsilon@1.0.0',
      'pkg:npm/zeta@1.0.0',
      'theta',
    ])
    const beta = Array.isArray(components) ? components[4] : undefined
    expect(Object.keys(beta ?? {})).toEqual([
      'type',
      'bom-ref',
      'name',
      'version',
      'scope',
      'components',
    ])
    expect(written['dependencies']).toContainEqual({ ref: 'theta' })
    expect(written['dependencies']).toContainEqual({
      ref: 'pkg:npm/beta@2.0.0',
      dependsOn: ['pkg:npm/alpha@1.0.0', 'pkg:npm/gamma@3.0.0'],
      provides: ['kappa', 'svc'],
    })
  })

  it('refuses a producer not read from a CycloneDX BOM', async () => {
    const { store, producer } = reactor(newStore())
    const overlays = new FactsSBOMOverlays(store, REGISTRY)
    await expect(writeCycloneDX(overlays, producer)).rejects.toEqual(
      new CycloneDXError('notRead', `Producer ${producer} was not read from a CycloneDX BOM`),
    )
  })

  // With no compositions, an entry states all, and no entry that more may exist.
  const MISSTATED: readonly { flags: FactsSBOMListFlags; dependsOn: boolean }[] = [
    { flags: { unresolved: true, incomplete: true }, dependsOn: false },
    { flags: { unresolved: true }, dependsOn: true },
  ]

  it('refuses a graph a BOM cannot give', async () => {
    const bom = { bomFormat: 'CycloneDX', specVersion: '1.6' }
    const cases = [
      (store: FactsSBOMStore<string>) => {
        const pkg = store.add({ kind: 'package', id: 'one' })
        const member = store.add({ kind: 'member', key: 'other', package: pkg })
        return store.add({ kind: 'workspace', root: member, members: [member] })
      },
      (store: FactsSBOMStore<string>) => {
        const pkg = store.add({ kind: 'package', id: 'one' })
        const group = store.add({ kind: 'dependencyGroup', name: 'main' })
        const member = store.add({
          kind: 'member',
          key: 'one',
          package: pkg,
          dependencyGroups: [group],
        })
        return store.add({ kind: 'workspace', root: member, members: [member] })
      },
      (store: FactsSBOMStore<string>) => {
        const root = store.add({ kind: 'package', id: 'root' })
        const two = store.add({ kind: 'package', id: 'two' })
        const leaf = store.add({ kind: 'dependency', package: two })
        const other = store.add({ kind: 'dependency', package: two, unresolved: true })
        const group = store.add({
          kind: 'dependencyGroup',
          name: 'dependencies',
          direct: [leaf],
        })
        const member = store.add({
          kind: 'member',
          key: 'root',
          package: root,
          dependencyGroups: [group],
        })
        return store.add({
          kind: 'workspace',
          root: member,
          members: [member],
          unreached: [other],
        })
      },
      ...MISSTATED.map(({ flags, dependsOn }) => (store: FactsSBOMStore<string>) => {
        const root = store.add({ kind: 'package', id: 'root' })
        const leaf = store.add({ kind: 'dependency', package: store.add({ kind: 'package', id: 'leaf' }) })
        const two = store.add({
          kind: 'dependency',
          package: store.add({ kind: 'package', id: 'two' }),
          ...flags,
          ...(dependsOn ? { dependsOn: [leaf] } : {}),
        })
        const group = store.add({ kind: 'dependencyGroup', name: 'dependencies', direct: [two] })
        const member = store.add({ kind: 'member', key: 'root', package: root, dependencyGroups: [group] })
        return store.add({ kind: 'workspace', root: member, members: [member] })
      }),
    ]
    for (const workspaceOf of cases) {
      const overlays = emptyOverlays()
      const workspace = workspaceOf(overlays.store)
      const producer = overlays.store.add({
        kind: 'producer',
        tool: 'cyclonedx',
        workspaces: [workspace],
      })
      overlays.set('cyclonedx.bom', [producer], bom)
      await expect(writeCycloneDX(overlays, producer)).rejects.toHaveProperty(
        'rule',
        'unwritable',
      )
    }
  })

  it.each([
    ['compositions', { compositions: [{ aggregate: 'complete', dependencies: ['nowhere'] }] }],
    ['a service entry', { services: [{ 'bom-ref': 'svc', name: 'svc' }], dependencies: [{ ref: 'svc', dependsOn: ['nowhere'] }] }],
    ['an entry of no service', { dependencies: [{ ref: 'app', dependsOn: [] }] }],
    ['entries that are no list', { dependencies: {} }],
  ])('refuses %s that the BOM would not read back', async (_, held) => {
    const overlays = emptyOverlays()
    const { store } = overlays
    const group = store.add({ kind: 'dependencyGroup', name: 'dependencies' })
    const member = store.add({
      kind: 'member',
      key: 'app',
      package: store.add({ kind: 'package', id: 'app' }),
      dependencyGroups: [group],
    })
    const workspace = store.add({ kind: 'workspace', root: member, members: [member] })
    const producer = store.add({ kind: 'producer', tool: 'cyclonedx', workspaces: [workspace] })
    overlays.set('cyclonedx.bom', [producer], {
      bomFormat: 'CycloneDX',
      specVersion: '1.6',
      ...held,
    })
    await expect(writeCycloneDX(overlays, producer)).rejects.toHaveProperty('rule', 'unwritable')
  })

  it('refuses entries that list a ref twice', async () => {
    const overlays = emptyOverlays()
    const { store } = overlays
    const one = store.add({ kind: 'package', id: 'one' })
    const group = store.add({ kind: 'dependencyGroup', name: 'dependencies', direct: [store.add({ kind: 'dependency', package: one })] })
    const member = store.add({ kind: 'member', key: 'app', package: store.add({ kind: 'package', id: 'app' }), dependencyGroups: [group] })
    const workspace = store.add({ kind: 'workspace', root: member, members: [member] })
    const producer = store.add({ kind: 'producer', tool: 'cyclonedx', workspaces: [workspace] })
    overlays.set('cyclonedx.bom', [producer], { bomFormat: 'CycloneDX', specVersion: '1.6' })
    overlays.set('cyclonedx.dependencies', [producer, store.add({ kind: 'package', id: 'app' })], [{ dependsOn: ['one', 'one'] }])
    await expect(writeCycloneDX(overlays, producer)).rejects.toThrow(new CycloneDXError('unwritable', 'An entry of app lists a ref twice'))
  })

  it('writes the first of a purl that is its bom-ref and another', async () => {
    const overlays = emptyOverlays()
    const { store } = overlays
    const group = store.add({ kind: 'dependencyGroup', name: 'dependencies' })
    const pkg = store.add({ kind: 'package', id: 'app' })
    const member = store.add({ kind: 'member', key: 'app', package: pkg, dependencyGroups: [group] })
    const workspace = store.add({ kind: 'workspace', root: member, members: [member] })
    const producer = store.add({ kind: 'producer', tool: 'cyclonedx', workspaces: [workspace] })
    overlays.set('cyclonedx.bom', [producer], { bomFormat: 'CycloneDX', specVersion: '1.6' })
    overlays.set('cyclonedx.purl', [producer, pkg], 'pkg:generic/app@1')
    overlays.set('cyclonedx.purlIsRef', [producer, pkg], true)
    const written = await writeCycloneDX(overlays, producer)
    expect(written['metadata']).toEqual({ component: { 'bom-ref': 'app', purl: 'app' } })
  })
})
