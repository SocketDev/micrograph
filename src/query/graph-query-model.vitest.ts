import { describe, expect, it } from 'vitest'

import { RICH_SBOM_SPEC } from '../format/document.js'
import { GraphQueryBudgetError, GraphQueryModel, GraphQueryWork, graphQueryRecords } from './graph-query-model.js'
import { GraphQueryEngine } from './graph-query.js'
import { memberLayers } from '../testing/test-utils.js'

describe('query models', () => {
  it('fail a meter once the clock passes the time limit', () => {
    const work = new GraphQueryWork('test', Infinity, 0)
    const after = performance.now() + 1
    while (performance.now() < after) {
      continue
    }
    expect(() => work.step(4095)).not.toThrow()
    expect(() => work.step()).toThrow(GraphQueryBudgetError)
  })

  it('stop a model load on the limits of the run loading it', async () => {
    const records = graphQueryRecords(RICH_SBOM_SPEC, memberLayers(12))
    const load = (work: GraphQueryWork) => GraphQueryModel.load(RICH_SBOM_SPEC, 'group', records, work)
    const full = new GraphQueryWork('test', Infinity)
    const model = await load(full)
    expect(full.held).toBe(model.held)
    const linear = model.size + model.step.targets.length
    await expect(load(new GraphQueryWork('test', linear))).rejects.toMatchObject({ budget: 'steps' })
    await expect(load(new GraphQueryWork('test', Infinity, Infinity, model.held - 1))).rejects.toMatchObject({
      budget: 'memory',
    })
    await load(new GraphQueryWork('test', Infinity, Infinity, model.held))
    const timed = new GraphQueryWork('test', Infinity, 0)
    const after = performance.now() + 1
    while (performance.now() < after) {
      continue
    }
    const large = graphQueryRecords(RICH_SBOM_SPEC, memberLayers(2000))
    await expect(GraphQueryModel.load(RICH_SBOM_SPEC, 'group', large, timed)).rejects.toMatchObject({
      budget: 'time',
    })
  })

  it('count an array the model shares once', async () => {
    const engine = new GraphQueryEngine(RICH_SBOM_SPEC, graphQueryRecords(RICH_SBOM_SPEC, memberLayers(4)))
    const model = await engine.model('unreached', new GraphQueryWork('test', Infinity))
    expect(model.cut).toBe(model.full)
    const shared = model.held
    const { of, members } = model.full
    model.cut = { of: Int32Array.from(of), members: { start: Int32Array.from(members.start), targets: Int32Array.from(members.targets) } }
    expect(model.held - shared).toBe(of.length + members.start.length + members.targets.length)
  })
})
