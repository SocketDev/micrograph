import { describe, expect, it } from 'vitest'

import { readOncePerSource } from './source-reads.js'
import { MicroSBOMStore } from './store.js'

function addProducer(store: MicroSBOMStore<string>, source: string): number {
  const member = store.add({ kind: 'member', key: '.' })
  const workspace = store.add({ kind: 'workspace', root: member, members: [member] })
  return store.add({ kind: 'producer', tool: 'test', source, workspaces: [workspace] })
}

function readOnce(store: MicroSBOMStore<string>, source: string): Promise<number> {
  return readOncePerSource(
    store,
    'test',
    source,
    () => new Error(`read ${source}`),
    async () => addProducer(store, source),
  )
}

describe('readOncePerSource', () => {
  it('refuses a source the store holds, however many it read after it', async () => {
    const store = new MicroSBOMStore((id: string) => id)
    for (let at = 0; at < 100; at++) {
      await readOnce(store, `${at}.json`)
    }
    await expect(readOnce(store, '0.json')).rejects.toThrow('read 0.json')
    await expect(readOnce(store, '99.json')).rejects.toThrow('read 99.json')
    await expect(readOnce(store, '100.json')).resolves.toBeTypeOf('number')
  })

  it('refuses a source being read', async () => {
    const store = new MicroSBOMStore((id: string) => id)
    const first = readOnce(store, 'a.json')
    await expect(readOnce(store, 'a.json')).rejects.toThrow('read a.json')
    await first
  })

  it('forgets the producers of a load that failed', async () => {
    const source = new MicroSBOMStore((id: string) => id)
    addProducer(source, 'a.json')
    const records: string[] = []
    for await (const record of source.records()) {
      records.push(record)
    }
    const doc: unknown[] = JSON.parse(`[${records.join(',')}]`)
    const fresh = new MicroSBOMStore((id: string) => id)
    await expect(fresh.loadWritten([...doc, doc.at(-1)])).rejects.toThrow(/repeats/)
    expect(fresh.resets).toBe(1)
    await expect(readOnce(fresh, 'a.json')).resolves.toBeTypeOf('number')
  })
})
