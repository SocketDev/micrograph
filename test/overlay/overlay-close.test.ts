import { describe, expect, it } from 'vitest'

import { FactsSBOMOverlays } from '../../src/overlay/overlay.js'
import { FACTS_SBOM_OVERLAYS } from '../../src/overlay/overlay-registry.js'
import { readCorpus } from '../helpers/test-corpus.js'
import { identity } from '../helpers/test-utils.js'

const TEXT = readCorpus('documents/workspaces-1.json')

describe('Closing overlays', () => {
  it('refuses every later read or write of values, and leaves the store to close apart', async () => {
    const overlays = await FactsSBOMOverlays.load(TEXT, identity, FACTS_SBOM_OVERLAYS)
    const [producer] = (await overlays.store.numbering()).table('producer')
    if (producer === undefined) {
      throw new Error('A producer')
    }
    overlays.set('producer', [producer], { name: 'tool' })
    const text = await overlays.store.text()
    overlays.close()
    expect(() => overlays.get('producer', [producer])).toThrow(/closed/)
    expect(() => overlays.set('producer', [producer], { name: 'tool' })).toThrow(/closed/)
    await expect(overlays.document()).rejects.toThrow(/closed/)
    expect(await overlays.store.text()).toBe(text)
    overlays.store.close()
    expect(overlays.store.size).toBe(0)
    await expect(overlays.store.text()).rejects.toThrow(/closed/)
    expect(() => overlays.store.add({ kind: 'package', id: 'a@1' })).toThrow(/closed/)
  })

  it('stop a write broken off early without holding the store', async () => {
    const overlays = await FactsSBOMOverlays.load(TEXT, identity, FACTS_SBOM_OVERLAYS)
    const whole = await overlays.document()
    for await (const piece of overlays.chunks(2)) {
      expect(piece.length).toBe(2)
      break
    }
    expect(await overlays.document()).toEqual(whole)
    overlays[Symbol.dispose]()
    await expect(overlays.document()).rejects.toThrow(/closed/)
  })
})
