import { afterEach, describe, expect, it } from 'vitest'

import { MICRO_SBOM_SPEC } from '../../src/format/document.js'
import { GraphBudgetError } from '../../src/graph/graph-errors.js'
import { GraphQueryEngine, Q } from '../../src/query/graph-query.js'
import { MicroSBOMStore } from '../../src/store/store.js'
import { documentOf } from '../helpers/test-record-list.js'
import { NATIVE, documentText } from '../helpers/test-query.js'
import { dependencyLayers, identity } from '../helpers/test-utils.js'

const INITIAL = NATIVE.engineMemory().limit
const TEXT = documentText(documentOf(MICRO_SBOM_SPEC, dependencyLayers(3)))
const PATHS = Q.paths('group', Q.nodes('dependencyGroup'), Q.nodes('dependency')).shortest(1000)

afterEach(() => NATIVE.setEngineMemoryLimit(INITIAL))

describe('engine memory', () => {
  it('holds no limit unless the host sets one', () => {
    expect(INITIAL).toBe(Infinity)
    NATIVE.setEngineMemoryLimit(1e9)
    expect(NATIVE.engineMemory().limit).toBe(1e9)
    NATIVE.setEngineMemoryLimit(Infinity)
    expect(NATIVE.engineMemory().limit).toBe(Infinity)
    expect(() => NATIVE.setEngineMemoryLimit(-1)).toThrow(/number of bytes/)
    expect(() => NATIVE.setEngineMemoryLimit(NaN)).toThrow(/number of bytes/)
  })

  it('draws what stores and engines hold until they close', async () => {
    const before = NATIVE.engineMemory().used
    const { store } = await MicroSBOMStore.load(TEXT, identity)
    const stored = NATIVE.engineMemory().used
    expect(stored).toBeGreaterThan(before)
    const engine = new GraphQueryEngine(MICRO_SBOM_SPEC, TEXT)
    expect(NATIVE.engineMemory().used).toBeGreaterThan(stored)
    engine.close()
    expect(NATIVE.engineMemory().used).toBe(stored)
    store.close()
    expect(NATIVE.engineMemory().used).toBeLessThan(stored)
  })

  it('refuses an engine the engine memory has no room for', () => {
    const { used, refused } = NATIVE.engineMemory()
    NATIVE.setEngineMemoryLimit(used)
    expect(() => new GraphQueryEngine(MICRO_SBOM_SPEC, TEXT)).toThrow(GraphBudgetError)
    expect(NATIVE.engineMemory()).toMatchObject({ used, refused: refused + 1 })
  })

  it('fails a run the engine has no room for, and runs it once there is', async () => {
    const engine = new GraphQueryEngine(MICRO_SBOM_SPEC, TEXT)
    const query = engine.compile(PATHS)
    const limit = NATIVE.engineMemory().used
    NATIVE.setEngineMemoryLimit(limit)
    const failed = await engine.run(query)
    expect(failed).toMatchObject({ ok: false, error: { kind: 'memory', message: `query takes the engine past its memory limit of ${limit} bytes` } })
    NATIVE.setEngineMemoryLimit(INITIAL)
    expect(await engine.run(query)).toMatchObject({ ok: true })
    engine.close()
  })

  it('refuses a build step the engine has no room for, writing nothing', async () => {
    const { store } = await MicroSBOMStore.load(TEXT, identity)
    const more = documentText(documentOf(MICRO_SBOM_SPEC, dependencyLayers(5)))
    const before = await store.text()
    const limit = NATIVE.engineMemory().used
    NATIVE.setEngineMemoryLimit(limit)
    const refused = store.addDocument(more)
    await expect(refused).rejects.toThrow(GraphBudgetError)
    await expect(refused).rejects.toMatchObject({ budget: 'engineMemory', limit })
    expect(NATIVE.engineMemory().used).toBe(limit)
    NATIVE.setEngineMemoryLimit(INITIAL)
    expect(await store.text()).toBe(before)
    await store.addDocument(more)
    expect(await store.text()).not.toBe(before)
    store.close()
  })

  it('fails a run over its own limit while another goes on', async () => {
    const deep = documentText(documentOf(MICRO_SBOM_SPEC, dependencyLayers(12)))
    const one = new GraphQueryEngine(MICRO_SBOM_SPEC, deep)
    const other = new GraphQueryEngine(MICRO_SBOM_SPEC, deep)
    const [over, within] = await Promise.all([
      one.run(one.compile(PATHS), { memoryLimit: 1 }),
      other.run(other.compile(PATHS)),
    ])
    expect(over).toMatchObject({ ok: false, error: { kind: 'memory' } })
    expect(within).toMatchObject({ ok: true })
    one.close()
    other.close()
  })
})
