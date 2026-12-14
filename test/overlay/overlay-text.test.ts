import { describe, expect, it } from 'vitest'

import {
  MICRO_SBOM_OVERLAYS,
  MICRO_SBOM_OVERLAY_DECLARATIONS,
  defineGraphOverlayRegistry,
} from '../../src/overlay/overlay-registry.js'
import { MicroSBOMOverlays } from '../../src/overlay/overlay.js'
import { lockfileDocument } from '../helpers/test-corpus-documents.js'
import { EXPORT_EXAMPLES } from '../helpers/test-export-reference.js'
import {
  GENERATED_REGISTRY,
  exportedText,
  generatedDocuments,
  twoProducers,
  withValues,
} from '../helpers/test-generated-values.js'
import { compactDocument, readCorpus } from '../helpers/test-corpus.js'
import { GUAVA, identity, reactor } from '../helpers/test-utils.js'

import type { GraphOverlayRegistry } from '../../src/overlay/overlay-registry.js'
import type { GeneratedValues } from '../helpers/test-generated-values.js'

async function chunked(overlays: MicroSBOMOverlays<string, GeneratedValues>, size: number): Promise<string> {
  const chunks: string[] = []
  for await (const chunk of overlays.chunks(size)) {
    expect(chunk.length).toBeLessThanOrEqual(size)
    chunks.push(chunk)
  }
  return chunks.join('')
}

async function expectWhole(overlays: MicroSBOMOverlays<string, GeneratedValues>): Promise<void> {
  expect(await chunked(overlays, 7)).toBe(await exportedText(overlays))
}

// Registers some overlays GENERATED_REGISTRY declares, but not its shared type.
const PRODUCERS_AND_WORKSPACES = defineGraphOverlayRegistry({
  ...MICRO_SBOM_OVERLAY_DECLARATIONS,
  'test.producer': { subject: 'producer', repeatable: false, value: { type: 'json' } },
  'test.workspace': { subject: 'workspace', repeatable: false, value: { type: 'json' } },
})

describe('MicroSBOMOverlays.chunks', () => {
  it('streams the text it writes whole, on the examples', async () => {
    for (const build of Object.values(EXPORT_EXAMPLES)) {
      const built = await build()
      await expectWhole(await MicroSBOMOverlays.load(JSON.stringify(await built.document()), identity, GENERATED_REGISTRY))
    }
  })

  it('streams the text it writes whole, on generated documents', async () => {
    const docs = await generatedDocuments(20)
    for (const [at, doc] of docs.entries()) {
      await expectWhole(await withValues(doc, at + 1))
    }
  })

  it('streams two producers sharing a workspace', async () => {
    const [doc = []] = await generatedDocuments(1)
    await expectWhole(await twoProducers(doc, 1))
  })

  it('writes a document loaded out of §6’s order in §6’s order, with values added or not', async () => {
    const load = (name: string) =>
      MicroSBOMOverlays.load(compactDocument(readCorpus(`format/micrographs/${name}.json`)), identity, GENERATED_REGISTRY)
    // The first use in walk order is one subject in both: walk order follows content, not numbering.
    const added = async (overlays: MicroSBOMOverlays<string, GeneratedValues>) => {
      let path: number[] = []
      for await (const first of overlays.subjects('test.use')) {
        path = first
        break
      }
      const numbering = await overlays.store.numbering()
      overlays.set('test.use', path.map(position => numbering.node(position)), { added: true })
      return overlays
    }
    const canonical = await load('generated-1')
    const expected = await exportedText(canonical)
    const expectedAdded = await exportedText(await added(canonical))
    expect(expectedAdded).not.toBe(expected)
    for (const name of ['reordered-packages', 'reordered-modules']) {
      const reordered = await load(name)
      expect(await exportedText(reordered), name).toBe(expected)
      expect(await exportedText(await added(reordered)), name).toBe(expectedAdded)
    }
  })

  it('refuses a chunk that cannot hold a surrogate pair', async () => {
    const [doc = []] = await generatedDocuments(1)
    const overlays = await withValues(doc, 1)
    await expect(overlays.chunks(1).next()).rejects.toThrow(RangeError)
  })
})

describe('MicroSBOMOverlays.chunks of overlays a document declares', () => {
  let built: Promise<string> | undefined
  const written = () => (built ??= lockfileDocument(1, 2, false).then(({ written }) => withValues(written, 1)).then(exportedText))
  for (const grow of [false, true]) {
    it(`writes the text after load${grow ? ' and growth' : ''} as a registry that has them`, async () => {
      const exported = async <Values>(registry: GraphOverlayRegistry<Values>) => {
        const overlays = await MicroSBOMOverlays.load(await written(), identity, registry)
        if (grow) {
          reactor(overlays.store)
        }
        return exportedText(overlays)
      }
      const expected = await exported(GENERATED_REGISTRY)
      expect(expected).toContain('test.lists')
      if (grow) {
        expect(expected).toContain(GUAVA)
      } else {
        expect(expected).toBe(await written())
      }
      for (const registry of [MICRO_SBOM_OVERLAYS, PRODUCERS_AND_WORKSPACES]) {
        expect(await exported(registry)).toBe(expected)
      }
    })
  }
})
