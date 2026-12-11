import { describe, expect, it } from 'vitest'

import { macrographText, richSBOMMacrograph } from './macrograph.js'
import { exportRichSBOM } from './rich-sbom-export.js'
import { RichSBOMOverlays } from '../overlay/overlay.js'
import { EXPORT_EXAMPLES } from '../testing/test-export-reference.js'
import {
  GENERATED_REGISTRY,
  exportedText,
  generatedDocuments,
  twoProducers,
  withValues,
} from '../testing/test-generated-values.js'
import { identity } from '../testing/test-utils.js'

import type { RichSBOMExportOptions } from './rich-sbom-export.js'
import type { GeneratedValues } from '../testing/test-generated-values.js'

async function text(
  overlays: RichSBOMOverlays<string, GeneratedValues>,
  options: RichSBOMExportOptions,
): Promise<string> {
  const chunks: string[] = []
  for await (const chunk of exportRichSBOM(overlays, options)) {
    if (options.size !== undefined) {
      expect(chunk.length).toBeLessThanOrEqual(options.size)
    }
    chunks.push(chunk)
  }
  return chunks.join('')
}

async function micrographText(
  overlays: RichSBOMOverlays<string, GeneratedValues>,
): Promise<string> {
  const chunks: string[] = []
  for await (const chunk of overlays.chunks()) {
    chunks.push(chunk)
  }
  return chunks.join('')
}

async function expectWhole(
  overlays: RichSBOMOverlays<string, GeneratedValues>,
): Promise<void> {
  const macrograph = macrographText(await richSBOMMacrograph(overlays))
  expect(await text(overlays, { encoding: 'macrograph' })).toBe(macrograph)
  expect(await text(overlays, { encoding: 'macrograph', size: 7 })).toBe(
    macrograph,
  )
  expect(await text(overlays, { encoding: 'micrograph', size: 7 })).toBe(
    await micrographText(overlays),
  )
}

describe('exportRichSBOM', () => {
  it('streams the macrograph it writes whole, on the examples', async () => {
    for (const build of Object.values(EXPORT_EXAMPLES)) {
      const built = await build()
      await expectWhole(
        await RichSBOMOverlays.load(
          await built.document(),
          identity,
          GENERATED_REGISTRY,
        ),
      )
    }
  })

  it('streams the macrograph it writes whole, on generated documents', async () => {
    const docs = await generatedDocuments(20)
    for (const [at, doc] of docs.entries()) {
      await expectWhole(await withValues(doc, at + 1))
    }
  })

  it('streams two producers sharing a workspace', async () => {
    const [doc = []] = await generatedDocuments(1)
    const composed = await twoProducers(doc, 1)
    expect(
      (await richSBOMMacrograph(composed)).producers.length,
    ).toBeGreaterThan(1)
    await expectWhole(composed)
  })

  it('refuses a chunk that cannot hold a surrogate pair', async () => {
    const [doc = []] = await generatedDocuments(1)
    const overlays = await withValues(doc, 1)
    for (const encoding of ['micrograph', 'macrograph'] as const) {
      await expect(
        exportRichSBOM(overlays, { encoding, size: 1 }).next(),
      ).rejects.toThrow(RangeError)
    }
  })
})
