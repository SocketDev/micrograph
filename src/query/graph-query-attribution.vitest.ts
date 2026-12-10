import { describe, expect, it } from 'vitest'

import { GraphAttribution } from './graph-query-attribution.js'
import { GraphCrossings } from './graph-query-members.js'
import { GraphQueryWork } from './graph-query-model.js'
import { ATLAS, atlas } from '../testing/test-atlas-docs.js'
import { modelOf } from '../testing/test-utils.js'

describe('attribution over a spec of another format', () => {
  it('attributes many subjects at once, through transfers', async () => {
    const model = await modelOf(ATLAS, 'route', atlas())
    const budget = new GraphQueryWork('test', 1e7)
    const crossings = await GraphCrossings.build(model, budget)
    const attribution = await GraphAttribution.build(model, [3, 4], budget)
    expect([...attribution.reachersOf(4).sources]).toEqual([11, 13])
    expect([...attribution.reachersOf(3).sources]).toEqual([12])
    expect([...attribution.intosOf(3, crossings, budget)]).toEqual([14, 15])
  })
})
