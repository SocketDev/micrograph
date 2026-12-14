import { describe, expect, it } from 'vitest'

import { FACTS_SBOM_SPEC } from '../../src/format/document.js'
import { FactsSBOMOverlays } from '../../src/overlay/overlay.js'
import { FACTS_SBOM_OVERLAYS } from '../../src/overlay/overlay-registry.js'
import { Q } from '../../src/query/graph-query.js'
import { factsSBOMQueryEngine, factsSBOMStoreQueryEngine } from '../../src/query/facts-sbom-query.js'
import { readCorpus } from '../helpers/test-corpus.js'
import { queryEngine } from '../helpers/test-query.js'
import { answered, identity, randomModules } from '../helpers/test-utils.js'

const DOC = randomModules(3, 3)
const TEXT = readCorpus('documents/workspaces-1.json')
const PATHS = Q.paths('group', Q.nodes('dependencyGroup'), Q.nodes('dependency'))
const ALL_PATHS = PATHS.all()
const USES = Q.subjects('group').under('use')

describe('Closing an engine', () => {
  it('refuses every later call, and its open streams and subject sets', async () => {
    const engine = queryEngine(FACTS_SBOM_SPEC, DOC)
    const uses = answered(await engine.run(engine.compile(USES))).value
    if (uses.sort !== 'subjects') {
      throw new Error('Expected subjects')
    }
    const stream = engine.stream(engine.compile(ALL_PATHS), { maxChunkBytes: 0 })
    expect((await stream.next()).value).toMatchObject({ chunk: 'items' })
    engine.close()
    await expect(stream.next()).rejects.toThrow(/closed/)
    await expect(uses.set.paths()).rejects.toThrow(/closed/)
    expect(() => engine.compile(USES)).toThrow(/closed/)
    expect(() => engine.setCacheLimit(0)).toThrow(/closed/)
    engine.close()
  })

  it('ends a run in flight with its answer or a refusal, never a crash', async () => {
    const engine = queryEngine(FACTS_SBOM_SPEC, DOC)
    const plans = [ALL_PATHS, USES, PATHS.count()].map(query => engine.compile(query))
    const running = plans.map(plan => engine.run(plan).then(() => 'answered', (error: unknown) => String(error)))
    engine.close()
    for (const outcome of await Promise.all(running)) {
      expect(outcome).toMatch(/answered|closed/)
    }
    const [first] = plans
    if (!first) {
      throw new Error('A plan')
    }
    await expect(engine.run(first)).rejects.toThrow(/closed/)
  })

  it('closes as a disposable', async () => {
    const engine = queryEngine(FACTS_SBOM_SPEC, DOC)
    const plan = engine.compile(USES)
    engine[Symbol.dispose]()
    await expect(engine.run(plan)).rejects.toThrow(/closed/)
  })

  it('leaves the overlays and store it read, and another engine over them, answering', async () => {
    const overlays = await FactsSBOMOverlays.load(TEXT, identity, FACTS_SBOM_OVERLAYS)
    const closed = factsSBOMQueryEngine(new TextEncoder().encode(TEXT), overlays)
    const fromStore = await factsSBOMStoreQueryEngine(overlays)
    const expected = answered(await closed.run(closed.compile(USES.ends()))).value
    closed.close()
    expect(answered(await fromStore.run(fromStore.compile(USES.ends()))).value).toEqual(expected)
    fromStore.close()
    expect((await overlays.store.numbering()).end).toBeGreaterThan(0)
  })
})
