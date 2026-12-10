import { describe, expect, it } from 'vitest'

import atlasJson from '../testing/test-atlas-spec.json' with { type: 'json' }
import { RICH_SBOM_SPEC } from '../format/document.js'
import { GraphQueryWork, graphQueryRecords } from './graph-query-model.js'
import { GraphOverlayIndex } from './graph-query-overlays.js'
import {
  ALL,
  GraphComplementError,
  GraphSubjectSet,
  GraphSubjectSetBuilder,
  GraphSubjectSpace,
  combineSets,
  liftTo,
  lowerTo,
} from './graph-query-subjects.js'
import { compileGraphSpec } from '../graph/graph-spec.js'
import { GraphDocumentStore } from '../graph/graph-store.js'
import { GraphOverlays } from '../overlay/overlay.js'
import { defineGraphOverlayRegistry } from '../overlay/overlay-registry.js'

import {
  GraphSubjectIndex,
  GraphTreeMeter,
  graphSubjectGraph,
} from '../overlay/subject-index.js'
import { ATLAS_OVERLAY_SPECS } from '../testing/test-atlas-overlays.generated.js'

const ATLAS = compileGraphSpec(atlasJson)
const ATLAS_HEADER = { is: 'atlas-header', format: 'atlas', version: 1 }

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

function work(): GraphQueryWork {
  return new GraphQueryWork('test', 1e7)
}

function spaceOf(doc: readonly unknown[]): GraphSubjectSpace {
  const graph = graphSubjectGraph(ATLAS, graphQueryRecords(ATLAS, doc))
  return new GraphSubjectSpace(
    ATLAS,
    graph,
    new GraphSubjectIndex(graph, new GraphTreeMeter(), ATLAS),
  )
}

async function pathsOf(
  space: GraphSubjectSpace,
  set: GraphSubjectSet,
): Promise<number[][]> {
  const found: number[][] = []
  for await (const path of set.paths(space)) {
    found.push(path)
  }
  return found.sort((x, y) => x.join().localeCompare(y.join()))
}

function legsAt(space: GraphSubjectSpace, stop: number): GraphSubjectSet {
  const out = new GraphSubjectSetBuilder(space, 'leg')
  for (const route of [11, 13]) {
    out.add(route, stop, ALL, [])
  }
  return out.done()
}

describe('subject sets over a spec of another format', () => {
  it('derives its lifts from the subject declarations alone', () => {
    const space = spaceOf(atlas())
    expect(space.lifts.map(({ type, from, to }) => [type, from, to])).toEqual([
      ['end', 'region', 'map'],
      ['end', 'route', 'region'],
      ['end', 'leg', 'route'],
      ['name', 'leg', 'place'],
    ])
  })

  it('holds a route under each region that lists it', async () => {
    const space = spaceOf(atlas())
    expect(space.prefixAt('route', 11, 0)).toEqual([17, 14])
    expect(space.prefixAt('route', 11, 1)).toEqual([17, 16])
    expect(space.prefixIndex('route', 11, [17, 16])).toBe(1)
    expect(await GraphSubjectSet.universe(space, 'leg').size(space, work()))
      .toBe(10)
  })

  it('lifts legs to their routes and regions', async () => {
    const space = spaceOf(atlas())
    const atD = legsAt(space, 6)
    expect(await pathsOf(space, atD)).toEqual([
      [17, 14, 11, 6],
      [17, 15, 13, 6],
      [17, 16, 11, 6],
    ])
    const regions = await liftTo(space, atD, 'region', work())
    expect(await pathsOf(space, regions)).toEqual([
      [17, 14],
      [17, 15],
      [17, 16],
    ])
  })

  it('lifts all but some legs to all but the routes they cover', async () => {
    const space = spaceOf(atlas())
    const notAlt = combineSets(
      space,
      GraphSubjectSet.universe(space, 'leg'),
      (await lowerTo(
        space,
        (() => {
          const out = new GraphSubjectSetBuilder(space, 'route')
          out.add(12, -1, ALL, [])
          return out.done()
        })(),
        'leg',
        work(),
      )),
      'except',
      work(),
    )
    const routes = await liftTo(space, notAlt, 'route', work())
    expect(routes.complemented).toBe(true)
    expect(await pathsOf(space, routes)).toEqual([
      [17, 14, 11],
      [17, 15, 13],
      [17, 16, 11],
    ])
    expect(
      await pathsOf(space, await liftTo(space, notAlt, 'route', work())),
    ).toEqual(await pathsOf(space, routes))
    const notD = combineSets(
      space,
      GraphSubjectSet.universe(space, 'leg'),
      legsAt(space, 6),
      'except',
      work(),
    )
    expect(
      (await pathsOf(space, await liftTo(space, notD, 'route', work()))).length,
    ).toBe(4)
  })

  it('lowers regions to the legs of their routes', async () => {
    const space = spaceOf(atlas())
    const east = new GraphSubjectSetBuilder(space, 'region')
    east.add(16, -1, ALL, [])
    const passed: number[] = []
    const legs = await lowerTo(space, east.done(), 'leg', work(), route => {
      passed.push(route)
    })
    expect(await pathsOf(space, legs)).toEqual([
      [17, 16, 11, 6],
      [17, 16, 11, 7],
      [17, 16, 11, 8],
    ])
    expect(passed).toEqual([11])
  })

  it('refuses to lower all but some subjects cell by cell', async () => {
    const space = spaceOf(atlas())
    await expect(
      lowerTo(space, GraphSubjectSet.universe(space, 'route'), 'leg', work()),
    ).rejects.toThrow(GraphComplementError)
  })
})

const ATLAS_OVERLAYS = defineGraphOverlayRegistry(ATLAS_OVERLAY_SPECS)

describe('overlay filters over a spec of another format', () => {
  it('finds the subjects an overlay value holds for', async () => {
    const doc = atlas()
    const space = spaceOf(doc)
    const overlays = new GraphOverlays(
      await GraphDocumentStore.read(ATLAS, doc),
      ATLAS_OVERLAYS,
    )
    overlays.set('atlas.toll', [17, 14, 11, 7], 2)
    overlays.set('atlas.toll', [17, 16, 11, 7], 3)
    overlays.set('atlas.toll', [17, 15, 13, 9], 2)
    const index = new GraphOverlayIndex(space, overlays)
    expect(index.kindOf('atlas.toll')).toBe('leg')
    const two = await index.matching('atlas.toll', { test: 'eq', value: 2 }, work())
    expect(await pathsOf(space, two)).toEqual([
      [17, 14, 11, 7],
      [17, 15, 13, 9],
    ])
    const any = await index.matching('atlas.toll', { test: 'exists' }, work())
    expect(
      await pathsOf(space, await liftTo(space, any, 'region', work())),
    ).toEqual([
      [17, 14],
      [17, 15],
      [17, 16],
    ])
  })
})

describe('subject sets over the Rich SBOM spec', () => {
  it('derives its lifts from its declarations', () => {
    const graph = graphSubjectGraph(RICH_SBOM_SPEC, [undefined])
    const space = new GraphSubjectSpace(
      RICH_SBOM_SPEC,
      graph,
      new GraphSubjectIndex(graph, new GraphTreeMeter(), RICH_SBOM_SPEC),
    )
    expect(
      space.lifts.map(({ type, from, to }) => `${type} ${from}→${to}`).sort(),
    ).toEqual([
      'end group→member',
      'end memberDependency→member',
      'end member→workspace',
      'end producerPackage→producer',
      'end use→group',
      'end workspace→producer',
      'level use→memberDependency',
      'name memberDependency→package',
      'name member→package',
      'name use→package',
      'reach use→producerPackage',
    ])
  })
})
