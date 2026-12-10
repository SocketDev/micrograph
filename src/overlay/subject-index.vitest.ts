import { describe, expect, it } from 'vitest'

import { RICH_SBOM_SPEC } from '../format/document.js'
import { GraphBuilder } from '../graph/graph-builder.js'
import { compileGraphSpec } from '../graph/graph-spec.js'
import { GraphRecordError } from '../graph/graph-validate.js'
import atlasJson from '../testing/test-atlas-spec.json' with { type: 'json' }
import {
  ATLAS_KIND_NAMES,
  atlasNodeInputOf,
} from '../testing/test-atlas.generated.js'
import { storeSubjectGraph } from './overlay.js'
import {
  RICH_SBOM_SUBJECT_PATHS,
  GraphSubjectIndex,
  GraphTreeMeter,
  RichSBOMBudgetError,
  RichSBOMSubjectIndex,
  RichSBOMTreeMeter,
} from './subject-index.js'
import { newStore, reactor, replaced } from '../testing/test-utils.js'

import type { AtlasNodeInput } from '../testing/test-atlas.generated.js'
import type { RichSBOMSubjectKind } from './overlay-registry.js'

const KINDS: readonly RichSBOMSubjectKind[] = [
  'producer',
  'workspace',
  'member',
  'group',
  'use',
  'memberDependency',
  'package',
  'producerPackage',
]

describe('GraphSubjectIndex', () => {
  it.for([reactor, replaced])(
    'counts, finds and names each subject under each scope as the walk lists it, %#',
    async fixture => {
      const { store } = fixture(newStore())
      const graph = storeSubjectGraph(store, await store.numbering())
      for (const kind of KINDS) {
        const index = new GraphSubjectIndex(graph, new GraphTreeMeter(), RICH_SBOM_SPEC)
        const paths: number[][] = []
        await index.forEach(kind, path => {
          paths.push([...path])
        })
        const depth = RICH_SBOM_SUBJECT_PATHS[kind].length
        for (const path of paths) {
          for (let length = 0; length <= depth; length++) {
            const scope = path.slice(0, length)
            const under = paths.filter(other =>
              scope.every((at, level) => other[level] === at),
            )
            expect(await index.count(kind, scope)).toBe(under.length)
            const position = index.offset(kind, scope, path)
            expect(under[position]).toEqual(path)
            expect(index.pathAt(kind, scope, position)).toEqual(path)
          }
        }
        expect(await index.count(kind, [graph.size])).toBeUndefined()
      }
    },
  )

  it('charges its meter for the trees it walks, past the limit with a typed error', async () => {
    const { store, producer } = reactor(newStore())
    const numbering = await store.numbering()
    const graph = storeSubjectGraph(store, numbering)
    const meter = new RichSBOMTreeMeter()
    await new RichSBOMSubjectIndex(graph, meter).count('use', [])
    expect(meter.used).toBeGreaterThan(0)
    const limited = new RichSBOMSubjectIndex(
      graph,
      new RichSBOMTreeMeter(meter.used - 1),
    )
    await expect(
      limited.count('use', [numbering.position(producer)]),
    ).rejects.toThrow(RichSBOMBudgetError)
  })
})

describe('GraphSubjectIndex over unions', () => {
  it('lists each union level by its own walks', async () => {
    const regionsUnion = (walk: string) => [
      { block: 'map' },
      { slot: 'regions' },
      { union: [{ each: 'routes', walk }] },
    ]
    const spec = compileGraphSpec({
      ...atlasJson,
      walks: {
        ...atlasJson.walks,
        plain: { from: 'route', roots: 'starts', step: 'next' },
        reversed: {
          from: 'route',
          roots: 'starts',
          step: 'next',
          rewrite: { slot: 'detours', from: 'take', to: 'skip' },
        },
      },
      subjects: {
        ...atlasJson.subjects,
        detoured: regionsUnion('route'),
        plain: regionsUnion('plain'),
        reversed: regionsUnion('reversed'),
      },
    })
    const store = new GraphBuilder(
      {
        spec,
        kinds: ATLAS_KIND_NAMES,
        inputOf: atlasNodeInputOf,
        refuse: (rule, message) => new GraphRecordError(rule, message),
      },
      (node: AtlasNodeInput<string>) => node,
    )
    const place = (code: string) => store.add({ of: 'place', code })
    const c = store.add({ of: 'stop', place: place('C') })
    const d = store.add({ of: 'stop', place: place('D') })
    const a = store.add({ of: 'stop', place: place('A'), next: [c] })
    const detour = store.add({ of: 'detour', skip: c, take: d })
    const route = store.add({
      of: 'route',
      label: 'r',
      starts: [a],
      detours: [detour],
    })
    const region = store.add({ of: 'region', name: 'n', routes: [route] })
    store.add({ of: 'map', title: 't', regions: [region] })
    const numbering = await store.numbering()
    const index = new GraphSubjectIndex(
      storeSubjectGraph(store, numbering),
      new GraphTreeMeter(),
      spec,
    )
    const reached = async (kind: string) => {
      const nodes: number[] = []
      await index.forEach(kind, path => {
        nodes.push(numbering.node(path.at(-1) ?? -1))
      })
      return nodes.sort((x, y) => x - y)
    }
    expect(await reached('detoured')).toEqual([d, a])
    expect(await reached('plain')).toEqual([c, a])
    expect(await reached('reversed')).toEqual([c, a])
  })
})
