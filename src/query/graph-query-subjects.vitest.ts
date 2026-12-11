import { describe, expect, it } from 'vitest'

import { MICRO_SBOM_HEADER, MICRO_SBOM_SPEC } from '../format/document.js'
import { Q } from './graph-query.js'
import { GraphDocumentStore } from '../graph/graph-store.js'
import { GraphOverlays } from '../overlay/overlay.js'
import { defineGraphOverlayRegistry } from '../overlay/overlay-registry.js'
import { ATLAS_OVERLAY_SPECS } from '../testing/test-atlas-overlays.generated.js'
import { queryEngine, queryPaths, subjectPaths, valueOf } from '../testing/test-query.js'
import { randomModules, reactorRecords } from '../testing/test-utils.js'
import { ATLAS, ATLAS_BUILT_INS, ATLAS_HEADER, randomAtlas } from '../testing/test-atlas-docs.js'
import { graphRecordOf } from '../graph/graph-validate.js'
import { forEachGraphSubject, graphSubjectGraph } from '../overlay/subject-index.js'

import type { GraphSpec } from '../graph/graph-spec.js'


// Route 11 runs A, B, D; route 12 detours at B to C. Regions north and east
// both list route 11; south's route 13 transfers into north, then reaches D.
function atlas(): unknown[] {
  return [
    ATLAS_HEADER,
    { is: 'place', code: 'A' },
    { is: 'place', code: 'B' },
    { is: 'place', code: 'C' },
    { is: 'place', code: 'D' },
    { is: 'stop', place: 3, unmapped: true },
    { is: 'stop', place: 4 },
    { is: 'stop', place: 2, next: [6] },
    { is: 'stop', place: 1, next: [7] },
    { is: 'stop', region: 14, next: [6] },
    { is: 'detour', skip: 7, take: 5 },
    { is: 'route', label: 'main', starts: [8] },
    { is: 'route', label: 'alt', starts: [8], detours: [10] },
    { is: 'route', label: 'main', starts: [9] },
    { is: 'region', name: 'north', routes: [11, 12] },
    { is: 'region', name: 'south', routes: [13] },
    { is: 'region', name: 'east', routes: [11] },
    { is: 'map', title: 't', regions: [14, 15, 16] },
  ]
}

const AT_D = Q.nodes('place', 'code', 'D').listers('at', 'stop')
const LEGS_AT_D = Q.occurrences('leg', AT_D).reaching()

describe('subject sets over a spec of another format', () => {
  it('lifts by the subject declarations alone', async () => {
    const engine = queryEngine(ATLAS, atlas())
    expect(await queryPaths(engine, Q.subjects('region', 'name', 'east').up('map'))).toEqual([[17]])
    expect(await queryPaths(engine, Q.subjects('route', 'label', 'alt').up('region'))).toEqual([[17, 14]])
    expect(await queryPaths(engine, Q.subjects('route', 'label', 'alt').under('leg').up('route'))).toEqual([[17, 14, 12]])
    expect(await queryPaths(engine, LEGS_AT_D.up('place'))).toEqual([[4]])
    expect(() => engine.compile(Q.subjects('place').up('route'))).toThrow(expect.objectContaining({ rule: 'spec' }))
  })

  it('holds a route under each region that lists it', async () => {
    const engine = queryEngine(ATLAS, atlas())
    const main = await queryPaths(engine, Q.subjects('route', 'label', 'main'))
    expect(main).toContainEqual([17, 14, 11])
    expect(main).toContainEqual([17, 16, 11])
    expect(await queryPaths(engine, Q.subjects('leg'))).toHaveLength(10)
  })

  it('lifts legs to their routes and regions', async () => {
    const engine = queryEngine(ATLAS, atlas())
    expect(await queryPaths(engine, LEGS_AT_D)).toEqual([
      [17, 14, 11, 6],
      [17, 15, 13, 9],
      [17, 15, 13, 6],
      [17, 16, 11, 6],
    ])
    expect(await queryPaths(engine, LEGS_AT_D.up('region'))).toEqual([
      [17, 14],
      [17, 15],
      [17, 16],
    ])
  })

  it('lifts all but some legs to all but the routes they cover', async () => {
    const engine = queryEngine(ATLAS, atlas())
    const notAlt = Q.subjects('leg').except(Q.subjects('route', 'label', 'alt').under('leg'))
    const routes = (await valueOf(engine, notAlt.up('route'), 'subjects')).value
    expect(routes.set.complemented).toBe(true)
    expect(await subjectPaths(routes)).toEqual([
      [17, 14, 11],
      [17, 15, 13],
      [17, 16, 11],
    ])
    expect(await queryPaths(engine, Q.subjects('leg').except(LEGS_AT_D).up('route'))).toEqual([
      [17, 14, 11],
      [17, 14, 12],
      [17, 16, 11],
    ])
  })

  it('lowers all but some routes to all but their legs', async () => {
    const engine = queryEngine(ATLAS, atlas())
    const allButAlt = Q.subjects('route').except(Q.subjects('route', 'label', 'alt'))
    const legs = (await valueOf(engine, allButAlt.under('leg'), 'subjects')).value
    expect(legs.set.complemented).toBe(true)
    expect(await subjectPaths(legs)).toEqual([
      [17, 14, 11, 8],
      [17, 14, 11, 7],
      [17, 14, 11, 6],
      [17, 15, 13, 9],
      [17, 15, 13, 6],
      [17, 16, 11, 8],
      [17, 16, 11, 7],
      [17, 16, 11, 6],
    ])
  })

  it('lowers regions to the legs of their routes', async () => {
    const engine = queryEngine(ATLAS, atlas())
    expect(await queryPaths(engine, Q.subjects('region', 'name', 'east').under('leg'))).toEqual([
      [17, 16, 11, 8],
      [17, 16, 11, 7],
      [17, 16, 11, 6],
    ])
  })
})

const ATLAS_OVERLAYS = defineGraphOverlayRegistry(ATLAS_OVERLAY_SPECS)

describe('overlay filters over a spec of another format', () => {
  it('finds the subjects an overlay value holds for', async () => {
    const doc = atlas()
    const overlays = new GraphOverlays(await GraphDocumentStore.read(ATLAS, doc), ATLAS_OVERLAYS, ATLAS_BUILT_INS)
    overlays.set('atlas.toll', [17, 14, 11, 7], 2)
    overlays.set('atlas.toll', [17, 16, 11, 7], 3)
    overlays.set('atlas.toll', [17, 15, 13, 9], 2)
    const engine = queryEngine(ATLAS, doc, { overlays })
    const toll = Q.overlay('atlas.toll')
    expect(await queryPaths(engine, Q.subjects('leg').where(toll.eq(2)))).toEqual([
      [17, 14, 11, 7],
      [17, 15, 13, 9],
    ])
    expect(await queryPaths(engine, Q.subjects('leg').where(toll.exists()).up('region'))).toEqual([
      [17, 14],
      [17, 15],
      [17, 16],
    ])
  })
})

describe('subject sets over the MicroSBOM spec', () => {
  it('lifts by its declarations', async () => {
    const engine = queryEngine(MICRO_SBOM_SPEC, reactorRecords())
    const tests = Q.subjects('group', 'name', 'test')
    const uses = tests.under('use')
    const a = Q.subjects('member', 'key', 'org.example:a')
    expect(await queryPaths(engine, tests.up('member'))).toEqual([[14, 13, 11]])
    expect(await queryPaths(engine, uses.up('group'))).toEqual([[14, 13, 11, 8]])
    expect(await queryPaths(engine, uses.up('memberDependency'))).toEqual([
      [14, 13, 11, 5],
      [14, 13, 11, 4],
    ])
    expect(await queryPaths(engine, uses.up('memberDependency').up('member'))).toEqual([[14, 13, 11]])
    expect(await queryPaths(engine, uses.up('memberDependency').up('package'))).toEqual([[1], [2]])
    expect(await queryPaths(engine, uses.up('package'))).toEqual([[1], [2]])
    expect(await queryPaths(engine, uses.up('producerPackage'))).toEqual([
      [14, 1],
      [14, 2],
    ])
    expect(await queryPaths(engine, uses.up('producerPackage').up('producer'))).toEqual([[14]])
    expect(await queryPaths(engine, a.up('workspace'))).toEqual([[14, 13]])
    expect(await queryPaths(engine, a.up('package'))).toEqual([[3]])
    expect(await queryPaths(engine, Q.subjects('workspace').up('producer'))).toEqual([[14]])
  })

  it.each([1, 2, 3])('keep the direct occurrences of some dependencies, modules %i', async seed => {
    const engine = queryEngine(MICRO_SBOM_SPEC, randomModules(seed))
    const dependencies = Q.named('package', 'id', 'p2@1').listers('subject', 'dependency')
    const { value } = await valueOf(engine, Q.occurrences('use', dependencies).direct(), 'occurrences')
    const reached = await subjectPaths({ sort: 'subjects', set: value.occurrences.reached })
    expect(reached.length).toBeGreaterThan(0)
    expect(reached.length).toBeLessThan((await queryPaths(engine, Q.subjects('use').direct())).length)
    expect(reached).toEqual(await queryPaths(engine, Q.subjects('use').at(dependencies).direct()))
  })
})

async function inSpecOrder(spec: GraphSpec, doc: readonly unknown[], kind: string): Promise<number[][]> {
  const records = doc.map((record, at) => (at === 0 ? undefined : graphRecordOf(spec, record, at)))
  const found: number[][] = []
  await forEachGraphSubject(spec, graphSubjectGraph(spec, records), kind, path => found.push([...path]))
  return found
}

describe('subject listings', () => {
  const docs: [string, GraphSpec, unknown[]][] = [
    ...[1, 2, 3, 4].map((seed): [string, GraphSpec, unknown[]] => [`modules ${seed}`, MICRO_SBOM_SPEC, randomModules(seed)]),
    ['reactor', MICRO_SBOM_SPEC, reactorRecords()],
    ...[1, 2, 3].map((seed): [string, GraphSpec, unknown[]] => [`atlas ${seed}`, ATLAS, randomAtlas(seed)]),
  ]

  it.each(docs)('follow the spec’s subject order, %s', async (_, spec, doc) => {
    const engine = queryEngine(spec, doc)
    for (const kind of spec.subjects.keys()) {
      const { value } = await valueOf(engine, Q.subjects(kind), 'subjects')
      const listing = await value.set.paths()
      expect(listing, kind).toMatchObject({ ok: true, value: await inSpecOrder(spec, doc, kind) })
    }
  })

  const shared = (unreachedFirst: boolean): unknown[] => [
    MICRO_SBOM_HEADER,
    { type: 'package', id: 'x@1' },
    { type: 'dependency', package: 1 },
    { type: 'member', key: 'm' },
    unreachedFirst ? { type: 'workspace', root: 3, members: [3], unreached: [2] } : { type: 'workspace', root: 3, members: [3] },
    unreachedFirst ? { type: 'workspace', root: 3, members: [3] } : { type: 'workspace', root: 3, members: [3], unreached: [2] },
    { type: 'producer', tool: 't', source: 's', workspaces: [4, 5] },
  ]

  const pathDependent: [string, unknown[]][] = [
    ...[1, 2, 3].map((seed): [string, unknown[]] => [`modules ${seed}`, randomModules(seed)]),
    ['unreached under the first workspace', shared(true)],
    ['unreached under the second workspace', shared(false)],
  ]

  async function membersAndTheirDependencies(doc: unknown[]) {
    const keyOf = (at: number | undefined) => {
      const record = at === undefined ? undefined : doc[at]
      return typeof record === 'object' && record !== null && 'key' in record && typeof record.key === 'string'
        ? record.key
        : undefined
    }
    const dependencies = await inSpecOrder(MICRO_SBOM_SPEC, doc, 'memberDependency')
    const keys = [...new Set(dependencies.flatMap(path => keyOf(path[2]) ?? []))]
    expect(keys.length).toBeGreaterThan(0)
    const members = await inSpecOrder(MICRO_SBOM_SPEC, doc, 'member')
    const prefixOf = (path: readonly number[]) => path.slice(0, 3).join()
    return {
      dependencies,
      keys,
      members,
      keyed: (key: string) => dependencies.filter(path => keyOf(path[2]) === key),
      under: (paths: readonly (readonly number[])[]) => {
        const prefixes = new Set(paths.map(prefixOf))
        return members.filter(path => prefixes.has(prefixOf(path)))
      },
    }
  }

  it.each(pathDependent)('select subjects by their anchor under each path above it, %s', async (_, doc) => {
    const engine = queryEngine(MICRO_SBOM_SPEC, doc)
    const { keys, keyed } = await membersAndTheirDependencies(doc)
    for (const key of keys) {
      expect(await queryPaths(engine, Q.subjects('memberDependency', 'key', key)), key).toEqual(keyed(key))
    }
  })

  it.each(pathDependent)('lower to subjects under each path above their anchor, %s', async (_, doc) => {
    const engine = queryEngine(MICRO_SBOM_SPEC, doc)
    const { keys, keyed } = await membersAndTheirDependencies(doc)
    for (const key of keys) {
      expect(await queryPaths(engine, Q.subjects('member', 'key', key).under('memberDependency')), key).toEqual(
        keyed(key),
      )
    }
  })

  it.each(pathDependent)('complement subjects under each path above their anchor, %s', async (_, doc) => {
    const engine = queryEngine(MICRO_SBOM_SPEC, doc)
    const { dependencies, keys, keyed, under } = await membersAndTheirDependencies(doc)
    for (const key of keys) {
      const rest = dependencies.filter(path => !keyed(key).includes(path))
      const others = Q.subjects('memberDependency').except(Q.subjects('memberDependency', 'key', key))
      expect(await queryPaths(engine, others), key).toEqual(rest)
      expect(await queryPaths(engine, others.up('member')), key).toEqual(under(rest))
    }
    expect(await queryPaths(engine, Q.subjects('memberDependency').up('member'))).toEqual(under(dependencies))
  })

  it.each([1, 2, 3])('keep that order for a subset, modules %i', async seed => {
    const doc = randomModules(seed)
    const engine = queryEngine(MICRO_SBOM_SPEC, doc)
    const { value } = await valueOf(engine, Q.subjects('group', 'name', 'test').under('use'), 'subjects')
    const named = (at: number | undefined) => {
      const record = at === undefined ? undefined : doc[at]
      return typeof record === 'object' && record !== null && 'name' in record ? record.name : undefined
    }
    const expected = (await inSpecOrder(MICRO_SBOM_SPEC, doc, 'use')).filter(path => named(path[3]) === 'test')
    expect(expected.length).toBeGreaterThan(0)
    expect(await subjectPaths(value)).toEqual(expected)
  })
})
