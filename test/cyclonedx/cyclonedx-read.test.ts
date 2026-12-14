import { describe, expect, it } from 'vitest'

import { validateMicroSBOM } from '../../src/format/validate.js'
import { MicroSBOMOverlays } from '../../src/overlay/overlay.js'
import {
  MICRO_SBOM_OVERLAY_DECLARATIONS,
  defineGraphOverlayRegistry,
} from '../../src/overlay/overlay-registry.js'
import { MicroSBOMStore } from '../../src/store/store.js'
import {
  CYCLONEDX_1_5,
  CYCLONEDX_1_7,
  CYCLONEDX_COMPOSITIONS,
  CYCLONEDX_DOCUMENTS,
  CYCLONEDX_FULL,
  CYCLONEDX_NO_ROOT,
  CYCLONEDX_ROOT_ONLY,
  CYCLONEDX_ROOT_UNSTATED,
  CYCLONEDX_STATED_TWICE,
  reorderedCycloneDX,
} from '../helpers/test-cyclonedx.js'
import { producersOf } from '../helpers/test-graph-view.js'
import { parseCycloneDX } from '../../src/cyclonedx/cyclonedx-bom.js'
import { CYCLONEDX_OVERLAY_DECLARATIONS, cycloneDXComponentOverlay } from '../../src/cyclonedx/cyclonedx-overlays.js'
import { GRAPH_MAX_VALUE_DEPTH } from '../../src/overlay/overlay-records.js'
import { nestedObjectText } from '../helpers/test-utils.js'
import { cycloneDXRun } from '../../src/cyclonedx/cyclonedx-equivalence.js'
import { addCycloneDX, cycloneDXPurl } from '../../src/cyclonedx/cyclonedx-read.js'

import type { MicroSBOMListFlags } from '../../src/format/document.js'
import type { ViewWorkspace } from '../helpers/test-graph-view.js'
import type { GraphOverlayValues } from '../../src/overlay/overlay-registry.js'
import type { JsonValue } from '../../src/util/canonical-json.js'
import type { CycloneDXComponentMember } from '../../src/cyclonedx/cyclonedx-overlays.js'

type Values = GraphOverlayValues<typeof REGISTRY>

const REGISTRY = defineGraphOverlayRegistry({
  ...MICRO_SBOM_OVERLAY_DECLARATIONS,
  ...CYCLONEDX_OVERLAY_DECLARATIONS,
})

async function read(json: unknown, source?: string) {
  const overlays = new MicroSBOMOverlays(new MicroSBOMStore((id: string) => id), REGISTRY)
  const producer = await addCycloneDX(overlays, json, source === undefined ? {} : { source })
  return { overlays, producer }
}

function packageNode(overlays: MicroSBOMOverlays<string, Values>, id: string): number {
  for (let node = 0; node < overlays.store.size; node++) {
    const stored = overlays.store.readStored(node)
    if (stored.kind === 'package' && stored.id === id) {
      return node
    }
  }
  throw new Error(`No package ${id}`)
}

// Each dependency by its package's id or `member:` its key, then `?` when unresolved.
// `?`: more may exist; `+`: more do.
function suffix(listed: MicroSBOMListFlags): string {
  return listed.incomplete ? '+' : listed.unresolved ? '?' : ''
}

function graphOf(workspace: ViewWorkspace | undefined) {
  const dependencies = workspace?.dependencies ?? []
  const name = (index: number) => {
    const dependency = dependencies[index]
    if (!dependency) {
      throw new Error(`No dependency ${index}`)
    }
    return 'member' in dependency
      ? `member:${dependency.member}${suffix(dependency)}`
      : `${dependency.package.id}${suffix(dependency)}`
  }
  return {
    groups: workspace?.members.map(({ key, dependencyGroups = [] }) => ({
      key,
      groups: dependencyGroups.map(({ name: group, direct = [], replacements, ...listed }) => ({
        group,
        direct: direct.map(name).sort(),
        replacements,
        more: suffix(listed),
      })),
    })),
    dependsOn: Object.fromEntries(
      dependencies.map((dependency, index) => [
        name(index),
        'dependsOn' in dependency ? (dependency.dependsOn ?? []).map(name).sort() : [],
      ]),
    ),
    unreached: (workspace?.unreached ?? []).map(name).sort(),
  }
}

describe('addCycloneDX', () => {
  it('reads a BOM as one producer, metadata.component as its one member', async () => {
    const { overlays, producer } = await read(CYCLONEDX_FULL, 'bom.json')
    const producers = await producersOf(overlays.store)
    expect(producers.map(({ tool, source }) => ({ tool, source }))).toEqual([
      { tool: 'cyclonedx', source: 'bom.json' },
    ])
    const [workspace] = producers[0]?.workspaces ?? []
    expect(workspace?.root).toBe('app')
    expect(workspace?.members.map(member => member.package)).toEqual([{ id: 'app' }])
    const app = [producer, packageNode(overlays, 'app')]
    expect([overlays.get('cyclonedx.name', app), overlays.get('cyclonedx.version', app)]).toEqual(['example-app', '1.0.0'])
    expect(graphOf(workspace)).toEqual({
      groups: [
        {
          key: 'app',
          groups: [
            {
              group: 'dependencies',
              direct: ['app-module', 'pkg:npm/alpha@1.0.0', 'pkg:npm/beta@2.0.0'],
              replacements: undefined,
              more: '+',
            },
          ],
        },
      ],
      dependsOn: {
        'app-module': ['iota'],
        iota: ['member:app+'],
        'member:app+': ['app-module', 'pkg:npm/alpha@1.0.0', 'pkg:npm/beta@2.0.0'],
        'pkg:npm/alpha@1.0.0': ['pkg:npm/beta@2.0.0', 'pkg:npm/epsilon@1.0.0?'],
        'pkg:npm/beta@2.0.0': ['pkg:npm/alpha@1.0.0', 'pkg:npm/gamma@3.0.0'],
        'pkg:npm/epsilon@1.0.0?': [],
        'pkg:npm/gamma@3.0.0': ['delta.txt'],
        'delta.txt': [],
        eta: ['theta'],
        theta: [],
        kappa: [],
        'pkg:npm/zeta@1.0.0?': [],
      },
      unreached: ['eta', 'kappa', 'pkg:npm/zeta@1.0.0?', 'theta'],
    })
  })

  it('reads what compositions state of each component: complete, incomplete in any variant, or unknown', async () => {
    const { overlays, producer } = await read(CYCLONEDX_COMPOSITIONS)
    const producers = await producersOf(overlays.store)
    expect(graphOf(producers[0]?.workspaces[0])).toEqual({
      groups: [
        {
          key: 'app',
          groups: [{ group: 'dependencies', direct: ['complete', 'first+', 'unknown?'], replacements: undefined, more: '+' }],
        },
      ],
      dependsOn: {
        complete: [],
        'first+': ['empty?'],
        'empty?': [],
        'unknown?': ['unstated?'],
        'unstated?': [],
        'open+': [],
      },
      unreached: ['open+'],
    })
    const entries = await overlays.under('cyclonedx.dependencies', [producer])
    expect([...entries]).toEqual([[packageNode(overlays, 'empty'), [[{}]]]])
  })

  it('refuses compositions that name what the BOM lacks, and skips what the core does not read', async () => {
    const bom = (compositions: JsonValue) => ({ ...CYCLONEDX_ROOT_ONLY, compositions })
    await expect(read(bom([{ aggregate: 'partial', dependencies: ['app'] }]))).rejects.toMatchObject({ rule: 'malformed' })
    await expect(read(bom([{ aggregate: 'unknown', dependencies: ['nowhere'] }]))).rejects.toMatchObject({ rule: 'unknownRef' })
    await expect(read(bom([
      { aggregate: 'incomplete', dependencies: ['app'] },
      { aggregate: 'incomplete_third_party_only', dependencies: ['app'] },
      { aggregate: 'not_specified', dependencies: ['app'] },
    ]))).resolves.toBeDefined()
    await expect(read({
      ...CYCLONEDX_ROOT_ONLY,
      metadata: {
        component: { type: 'application', 'bom-ref': 'app', name: 'app' },
        tools: { components: [{ type: 'application', 'bom-ref': 'scanner', name: 'scanner' }] },
      },
      services: [{ 'bom-ref': 'api', name: 'api' }],
      compositions: [{ aggregate: 'complete', dependencies: ['scanner', 'api', 'urn:cdx:other/1#app'] }],
    })).resolves.toBeDefined()
  })

  it('keeps every entry and composition as stated: every edge the entries list, a reading for each composition, and entries the graph does not state', async () => {
    const { overlays, producer } = await read(CYCLONEDX_STATED_TWICE)
    const producers = await producersOf(overlays.store)
    const workspace = producers[0]?.workspaces[0]
    const { groups, unreached } = graphOf(workspace)
    expect({ groups, unreached }).toEqual({
      groups: [
        {
          key: 'app',
          groups: [
            { group: 'dependencies', direct: ['one', 'one+'], replacements: undefined, more: '?' },
            { group: 'dependencies.2', direct: ['one', 'one+'], replacements: undefined, more: '+' },
          ],
        },
      ],
      unreached: [],
    })
    const listed = workspace?.dependencies ?? []
    const named = (index: number) => {
      const dependency = listed[index]
      return dependency && 'package' in dependency ? `${dependency.package.id}${suffix(dependency)}` : `${index}`
    }
    expect(listed.map((_, index) => `${named(index)} → ${(listed[index]?.dependsOn ?? []).map(named).join(' ')}`).sort()).toEqual([
      'one → two three?',
      'one+ → two three?',
      'three? → ',
      'two → ',
    ])
    const entries = await overlays.under('cyclonedx.dependencies', [producer])
    expect(Object.fromEntries([...entries].map(([pkg, value]) => [overlays.store.identity(pkg, 'id'), value]))).toEqual({
      app: [[{ dependsOn: ['api', 'one'] }]],
      one: [[{ dependsOn: ['three'], provides: ['api'] }, { dependsOn: ['two'] }]],
      two: [[{}, {}]],
    })
    expect(overlays.get('cyclonedx.bom', [producer])?.['dependencies']).toEqual([{ ref: 'api', dependsOn: ['one', 'two'] }])
  })

  it('reads many entries of one component as one dependency, so a graph grows with the BOM', async () => {
    const refs = Array.from({ length: 50 }, (_, at) => `c${at}`)
    const { overlays } = await read({
      bomFormat: 'CycloneDX',
      specVersion: '1.6',
      components: ['x', ...refs].map(ref => ({ type: 'library', 'bom-ref': ref, name: ref })),
      dependencies: refs.flatMap(ref => [
        { ref: 'x', dependsOn: [ref] },
        { ref, dependsOn: ['x'] },
      ]),
    })
    const producers = await producersOf(overlays.store)
    const listed = producers[0]?.workspaces[0]?.dependencies ?? []
    expect(listed).toHaveLength(refs.length + 1)
    expect(listed.reduce((edges, { dependsOn }) => edges + (dependsOn?.length ?? 0), 0)).toBe(2 * refs.length)
  })

  it('reads a BOM that describes no component as a member keyed by no bom-ref, of unknown dependencies', async () => {
    const { overlays } = await read(CYCLONEDX_NO_ROOT)
    const producers = await producersOf(overlays.store)
    expect(graphOf(producers[0]?.workspaces[0])).toEqual({
      groups: [{ key: '', groups: [{ group: 'dependencies', direct: [], replacements: undefined, more: '?' }] }],
      dependsOn: { one: ['two?'], 'two?': [] },
      unreached: ['one', 'two?'],
    })
    expect(producers[0]?.workspaces[0]?.members[0]?.package).toBeUndefined()
  })

  it('writes a dependency on metadata.component as a native graph writes one on a workspace member', async () => {
    const { overlays } = await read(CYCLONEDX_ROOT_UNSTATED)
    const { o: _, ...imported } = await overlays.store.document()
    const store = new MicroSBOMStore((id: string) => id)
    const group = store.add({ kind: 'dependencyGroup', name: 'dependencies', unresolved: true })
    const member = store.add({ kind: 'member', key: 'app', package: store.add({ kind: 'package', id: 'app' }), dependencyGroups: [group] })
    const module = store.add({ kind: 'dependency', member, unresolved: true })
    const one = store.add({ kind: 'dependency', package: store.add({ kind: 'package', id: 'one' }), dependsOn: [module] })
    const workspace = store.add({ kind: 'workspace', root: member, members: [member], unreached: [one, module] })
    store.add({ kind: 'producer', tool: 'cyclonedx', run: cycloneDXRun(CYCLONEDX_ROOT_UNSTATED), workspaces: [workspace] })
    expect(imported).toEqual(await store.document())
  })

  it('gives a root with no dependencies entry an unresolved group', async () => {
    const { overlays } = await read(CYCLONEDX_ROOT_UNSTATED)
    const producers = await producersOf(overlays.store)
    expect(graphOf(producers[0]?.workspaces[0])).toEqual({
      groups: [{ key: 'app', groups: [{ group: 'dependencies', direct: [], replacements: undefined, more: '?' }] }],
      dependsOn: { one: ['member:app?'], 'member:app?': [] },
      unreached: ['member:app?', 'one'],
    })
  })

  it('keeps the BOM, each component’s members, nesting and provides in overlays', async () => {
    const { overlays, producer } = await read(CYCLONEDX_FULL)
    const at = (id: string) => [producer, packageNode(overlays, id)]
    const { components: _, dependencies: __, metadata, ...rest } = CYCLONEDX_FULL
    expect(overlays.get('cyclonedx.bom', [producer])).toEqual({
      ...rest,
      metadata: {
        lifecycles: [{ phase: 'build' }],
        tools: expect.anything(),
        properties: [{ name: 'example:note', value: 'kept' }],
      },
    })
    expect(metadata).toHaveProperty('component')
    expect(overlays.get('cyclonedx.name', at('app'))).toBe('example-app')
    expect(overlays.get('cyclonedx.tags', at('pkg:npm/alpha@1.0.0'))).toEqual(['second', 'first'])
    expect(overlays.get('cyclonedx.modified', at('pkg:npm/alpha@1.0.0'))).toBe(false)
    expect(overlays.get('cyclonedx.parent', at('app-module'))).toBe('app')
    expect(overlays.get('cyclonedx.parent', at('delta.txt'))).toBe('pkg:npm/gamma@3.0.0')
    expect(overlays.get('cyclonedx.parent', at('pkg:npm/beta@2.0.0'))).toBeUndefined()
    expect(overlays.get('cyclonedx.dependencies', at('pkg:npm/beta@2.0.0'))).toEqual([
      { dependsOn: ['pkg:npm/alpha@1.0.0', 'pkg:npm/gamma@3.0.0'], provides: ['kappa', 'svc'] },
    ])
    expect(overlays.get('cyclonedx.dependencies', at('kappa'))).toEqual([{ provides: [] }])
    expect(overlays.get('cyclonedx.dependencies', at('theta'))).toBeUndefined()
    expect(overlays.get('cyclonedx.purlIsRef', at('pkg:npm/alpha@1.0.0'))).toBe(true)
    expect(overlays.get('cyclonedx.purl', at('pkg:npm/alpha@1.0.0'))).toBeUndefined()
    expect(overlays.get('cyclonedx.purl', at('eta'))).toBe('pkg:generic/eta@1')
    expect(overlays.get('cyclonedx.purlIsRef', at('eta'))).toBeUndefined()
    expect(cycloneDXPurl(overlays, at('pkg:npm/alpha@1.0.0'), 'pkg:npm/alpha@1.0.0')).toBe(
      'pkg:npm/alpha@1.0.0',
    )
    expect(cycloneDXPurl(overlays, at('eta'), 'eta')).toBe('pkg:generic/eta@1')
    expect(cycloneDXPurl(overlays, at('theta'), 'theta')).toBeUndefined()
  })

  it('holds typed members as the BOM gives them, long lists in chunks', async () => {
    const { overlays, producer } = await read(CYCLONEDX_FULL)
    const at = (id: string) => [producer, packageNode(overlays, id)]
    const alpha = parseCycloneDX(CYCLONEDX_FULL).components.find(({ bomRef }) => bomRef === 'pkg:npm/alpha@1.0.0')
    const typed: readonly CycloneDXComponentMember[] = ['supplier', 'manufacturer', 'authors', 'hashes', 'externalReferences']
    for (const member of typed) {
      const value = alpha?.members.get(member)
      expect(value).toBeDefined()
      expect(overlays.get(cycloneDXComponentOverlay(member), at('pkg:npm/alpha@1.0.0'))).toEqual(value)
    }
    expect(overlays.get('cyclonedx.externalReferences', at('pkg:npm/zeta@1.0.0'))).toHaveLength(9)
    expect((await overlays.document()).c).toContainEqual(
      expect.objectContaining({ n: 'cyclonedx.externalReferences//url/entries/chunk' }),
    )
  })

  it('writes documents the validator accepts, lockfile form included', async () => {
    for (const [, json] of CYCLONEDX_DOCUMENTS) {
      const { overlays } = await read(json)
      expect(await validateMicroSBOM(JSON.stringify(await overlays.document()), REGISTRY)).toEqual([])
    }
  })

  it('gives equivalent BOMs the same document', async () => {
    for (const [, json] of CYCLONEDX_DOCUMENTS) {
      const { overlays } = await read(json)
      const { overlays: reordered } = await read(reorderedCycloneDX(json))
      expect(JSON.stringify(await reordered.document())).toBe(
        JSON.stringify(await overlays.document()),
      )
    }
  })

  it('writes its overlays undeclared, as built-ins', async () => {
    const { overlays } = await read(CYCLONEDX_FULL, 'bom.json')
    const doc = await overlays.document()
    expect((doc.o ?? []).some(record => record.n.startsWith('cyclonedx.'))).toBe(true)
    expect(doc.e).toBeUndefined()
  })

  it('reads BOMs into one store as producers of their own', async () => {
    const { overlays, producer } = await read(CYCLONEDX_FULL, 'full.json')
    const other = await addCycloneDX(overlays, CYCLONEDX_1_5, { source: 'other.json' })
    expect(other).not.toBe(producer)
    const producers = await producersOf(overlays.store)
    expect(producers.map(({ source }) => source)).toEqual(['full.json', 'other.json'])
    expect(await validateMicroSBOM(JSON.stringify(await overlays.document()), REGISTRY)).toEqual([])
  })

  it('reads two BOMs with one source as two producers, named by their runs', async () => {
    const { overlays, producer } = await read(CYCLONEDX_FULL, 'bom.json')
    const other = await addCycloneDX(overlays, CYCLONEDX_1_5, { source: 'bom.json' })
    expect(other).not.toBe(producer)
    const producers = await producersOf(overlays.store)
    expect(producers.map(({ source, run }) => `${source} ${run}`).sort()).toEqual(
      [`bom.json ${cycloneDXRun(CYCLONEDX_FULL)}`, `bom.json ${cycloneDXRun(CYCLONEDX_1_5)}`].sort(),
    )
    expect(await validateMicroSBOM(JSON.stringify(await overlays.document()), REGISTRY)).toEqual([])
  })

  it('reads one BOM, or an equivalent one, as one producer', async () => {
    const { overlays, producer } = await read(CYCLONEDX_FULL, 'bom.json')
    const before = JSON.stringify(await overlays.document())
    expect(await addCycloneDX(overlays, CYCLONEDX_FULL, { source: 'bom.json' })).toBe(producer)
    expect(await addCycloneDX(overlays, reorderedCycloneDX(CYCLONEDX_FULL), { source: 'bom.json' })).toBe(producer)
    expect(JSON.stringify(await overlays.document())).toBe(before)
  })

  // The BOM's members are one value, with metadata.properties[0].value four below it.
  it.for([
    ['is not I-JSON', '"example-module"', '"example-\\ud800"', 'The BOM has a lone surrogate'],
    [
      'nests a value too deep for an overlay',
      '"kept"',
      nestedObjectText(GRAPH_MAX_VALUE_DEPTH - 3),
      `The BOM's members nest deeper than ${GRAPH_MAX_VALUE_DEPTH}`,
    ],
  ])('refuses a BOM that %s before changing the store', async ([, found = '', replacement = '', message = '']) => {
    const { overlays } = await read(CYCLONEDX_1_5, 'other.json')
    const before = JSON.stringify(await overlays.document())
    const text = JSON.stringify(CYCLONEDX_FULL)
    expect(text).toContain(found)
    const broken: unknown = JSON.parse(text.replace(found, replacement))
    await expect(addCycloneDX(overlays, broken, { source: 'bom.json' })).rejects.toMatchObject({
      rule: 'malformed',
      message: expect.stringContaining(message),
    })
    expect(JSON.stringify(await overlays.document())).toBe(before)
    await addCycloneDX(overlays, CYCLONEDX_FULL, { source: 'bom.json' })
  })

  it('takes overlapping reads of one source', async () => {
    const overlays = new MicroSBOMOverlays(new MicroSBOMStore((id: string) => id), REGISTRY)
    await Promise.all([
      addCycloneDX(overlays, CYCLONEDX_FULL, { source: 'bom.json' }),
      addCycloneDX(overlays, CYCLONEDX_1_5, { source: 'bom.json' }),
      addCycloneDX(overlays, CYCLONEDX_FULL, { source: 'bom.json' }),
    ])
    const producers = await producersOf(overlays.store)
    expect(producers.map(({ run }) => run).sort()).toEqual(
      [cycloneDXRun(CYCLONEDX_FULL), cycloneDXRun(CYCLONEDX_1_5)].sort(),
    )
  })

  it('reads a cycle into a loaded store as into the one it was written from', async () => {
    const { overlays: first } = await read(CYCLONEDX_1_7)
    const overlays = await MicroSBOMOverlays.load(JSON.stringify(await first.document()), (id: string) => id, REGISTRY)
    const cyclic = {
      ...CYCLONEDX_1_5,
      dependencies: [
        { ref: 'app', dependsOn: ['one'] },
        { ref: 'one', dependsOn: ['two'] },
        { ref: 'two', dependsOn: ['one'] },
      ],
    }
    await addCycloneDX(overlays, cyclic)
    await addCycloneDX(first, cyclic)
    expect(JSON.stringify(await overlays.document())).toBe(JSON.stringify(await first.document()))
  })
})
