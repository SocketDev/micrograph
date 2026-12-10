import { describe, expect, it } from 'vitest'

import { RICH_SBOM_SPEC } from '../format/document.js'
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
