import { describe, expect, it } from 'vitest'
import { FactsSBOMOverlays } from '../../src/overlay/overlay.js'
import { GraphQueryEngine, Q } from '../../src/query/graph-query.js'
import { CORPUS_REGISTRIES, compactDocument, readCorpus } from '../helpers/test-corpus.js'
import { identity, newStore } from '../helpers/test-utils.js'

const registry = CORPUS_REGISTRIES['facts-sbom']

function textOf(name: string): string {
  return compactDocument(readCorpus(`documents/${name}.json`))
}

describe('Held bytes', () => {
  it('counts a store growing as it adds documents', async () => {
    const store = newStore()
    const empty = store.heldBytes()
    await store.addDocument(textOf('workspaces-1'))
    const one = store.heldBytes()
    expect(one).toBeGreaterThan(empty)
    await store.addDocument(textOf('workspaces-2'))
    expect(store.heldBytes()).toBeGreaterThan(one)
  })

  it('counts an engine’s records, the overlay values sent to it and its caches', async () => {
    const overlays = await FactsSBOMOverlays.load(textOf('workspaces-1'), identity, registry)
    const queries = await GraphQueryEngine.ofStore(overlays.store, { overlays })
    const fresh = queries.heldBytes()
    expect(fresh.records).toBeGreaterThan(0)
    expect(fresh.index).toBeGreaterThan(0)
    expect(fresh.overlays).toBe(0)
    expect(fresh.total).toBe(fresh.records + fresh.index + fresh.overlays + fresh.caches)

    await queries.run(queries.compile(Q.subjects('memberDependency').where(Q.overlay('declarations').exists())))
    const ran = queries.heldBytes()
    expect(ran.records).toBe(fresh.records)
    expect(ran.index).toBe(fresh.index)
    expect(ran.overlays).toBeGreaterThan(0)
    expect(ran.caches).toBeGreaterThan(fresh.caches)
    expect(ran.total).toBe(ran.records + ran.index + ran.overlays + ran.caches)

    queries.setCacheLimit(0)
    await queries.run(queries.compile(Q.subjects('package')))
    expect(queries.heldBytes().caches).toBe(0)

    await queries.run(queries.compile(Q.subjects('memberDependency').where(Q.overlay('declarations').exists())))
    queries.close()
    expect(queries.heldBytes()).toEqual({ records: 0, index: 0, overlays: 0, caches: 0, total: 0 })
  })
})
