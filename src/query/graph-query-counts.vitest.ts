import { describe, expect, it } from 'vitest'

import { identityCounts } from './graph-query-counts.js'
import { GraphQueryBudgetError, GraphQueryWork } from './graph-query-model.js'
import { countPaths, subgraph } from './graph-query-paths.js'
import { ATLAS, atlas, randomAtlas } from '../testing/test-atlas-docs.js'
import { modelOf } from '../testing/test-utils.js'

function work(limit = 1e7): GraphQueryWork {
  return new GraphQueryWork('test', limit)
}

describe('path counts per walk identity', () => {
  it('counts each route’s paths under its detours', async () => {
    const model = await modelOf(ATLAS, 'route', atlas())
    const toD = await identityCounts(model, model.naming([4]), work())
    const byRoute = (route: number) => toD.count(model.identityOf[route] ?? -1)
    expect([byRoute(11), byRoute(12), byRoute(13)]).toEqual([1, 0, 1])
    const toC = await identityCounts(model, model.naming([3]), work())
    expect(toC.count(model.identityOf[12] ?? -1)).toBe(1)
    expect(toC.count(model.identityOf[11] ?? -1)).toBe(0)
  })

  it('fails loudly past its budget', async () => {
    const model = await modelOf(ATLAS, 'route', atlas())
    await expect(
      identityCounts(model, model.naming([4]), work(3)),
    ).rejects.toThrow(GraphQueryBudgetError)
  })
})

describe('counting by shadow delta', () => {
  it.each(Array.from({ length: 40 }, (_, seed) => seed + 1))(
    'counts what each walk source’s sub-graph counts, seed %i',
    async seed => {
      const model = await modelOf(ATLAS, 'route', randomAtlas(seed))
      for (const place of [1, 2, 3, 4]) {
        const targets = model.naming([place])
        const delta = await identityCounts(model, targets, work())
        for (const route of model.positionsOf(
          ATLAS.kindIndex.get('route') ?? -1,
        )) {
          const graph = subgraph(model, route, targets, work())
          const { count } = await countPaths(graph, work())
          expect(BigInt(delta.count(model.identityOf[route] ?? -1))).toBe(
            BigInt(count),
          )
        }
      }
    },
  )
})
