import { describe, expect, it } from 'vitest'

import { macrographText, microSBOMMacrograph } from '../../src/format/macrograph.js'
import { exportMicroSBOM } from '../../src/format/micro-sbom-export.js'
import { importMicroSBOM } from '../../src/format/micro-sbom-import.js'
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

import type { MicroSBOMExportOptions } from '../../src/format/micro-sbom-export.js'
import type { GraphOverlayRegistry } from '../../src/overlay/overlay-registry.js'
import type { GeneratedValues } from '../helpers/test-generated-values.js'

async function text(
  overlays: MicroSBOMOverlays<string, GeneratedValues>,
  options: MicroSBOMExportOptions,
): Promise<string> {
  const chunks: string[] = []
  for await (const chunk of exportMicroSBOM(overlays, options)) {
    if (options.size !== undefined) {
      expect(chunk.length).toBeLessThanOrEqual(options.size)
    }
    chunks.push(chunk)
  }
  return chunks.join('')
}

async function micrographText(
  overlays: MicroSBOMOverlays<string, GeneratedValues>,
): Promise<string> {
  const chunks: string[] = []
  for await (const chunk of overlays.chunks()) {
    chunks.push(chunk)
  }
  return chunks.join('')
}

// Registers some overlays GENERATED_REGISTRY declares, but not its shared type.
const PRODUCERS_AND_WORKSPACES = defineGraphOverlayRegistry({
  ...MICRO_SBOM_OVERLAY_DECLARATIONS,
  'test.producer': { subject: 'producer', repeatable: false, value: { type: 'json' } },
  'test.workspace': { subject: 'workspace', repeatable: false, value: { type: 'json' } },
})

type Open = <Values>(registry: GraphOverlayRegistry<Values>) => Promise<MicroSBOMOverlays<string, Values>>

async function exported<Values>(
  overlays: MicroSBOMOverlays<string, Values>,
  grow: boolean,
  encoding: 'micrograph' | 'macrograph',
): Promise<string> {
  if (grow) {
    reactor(overlays.store)
  }
  return exportedText(overlays, { encoding })
}

async function expectWhole(
  overlays: MicroSBOMOverlays<string, GeneratedValues>,
): Promise<void> {
  const macrograph = macrographText(await microSBOMMacrograph(overlays))
  expect(await text(overlays, { encoding: 'macrograph' })).toBe(macrograph)
  expect(await text(overlays, { encoding: 'macrograph', size: 7 })).toBe(
    macrograph,
  )
  expect(await text(overlays, { encoding: 'micrograph', size: 7 })).toBe(
    await micrographText(overlays),
  )
}

describe('exportMicroSBOM', () => {
  it('streams the macrograph it writes whole, on the examples', async () => {
    for (const build of Object.values(EXPORT_EXAMPLES)) {
      const built = await build()
      await expectWhole(
        await MicroSBOMOverlays.load(
          JSON.stringify(await built.document()),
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
      (await microSBOMMacrograph(composed)).producers.length,
    ).toBeGreaterThan(1)
    await expectWhole(composed)
  })

  it('writes a micrograph loaded out of §6’s order in §6’s order, with values added or not', async () => {
    const load = (name: string) =>
      MicroSBOMOverlays.load(compactDocument(readCorpus(`format/micrographs/${name}.json`)), identity, GENERATED_REGISTRY)
    // The first use in walk order is one subject in both: walk order follows content, not numbering.
    const added = async (overlays: MicroSBOMOverlays<string, GeneratedValues>) => {
      let path: number[] = []
      for await (const first of overlays.subjects('test.use')) {
        path = first
        break
      }
      const numbering = await overlays.store.documentNumbering()
      overlays.set('test.use', path.map(position => numbering.node(position)), { added: true })
      return overlays
    }
    const canonical = await load('generated-1')
    const expected = await exportedText(canonical, { encoding: 'micrograph' })
    const expectedAdded = await exportedText(await added(canonical), { encoding: 'micrograph' })
    expect(expectedAdded).not.toBe(expected)
    for (const name of ['reordered-packages', 'reordered-modules']) {
      const reordered = await load(name)
      expect(await exportedText(reordered, { encoding: 'micrograph' }), name).toBe(expected)
      expect(await exportedText(await added(reordered), { encoding: 'micrograph' }), name).toBe(expectedAdded)
    }
  })

  it('refuses a chunk that cannot hold a surrogate pair', async () => {
    const [doc = []] = await generatedDocuments(1)
    const overlays = await withValues(doc, 1)
    for (const encoding of ['micrograph', 'macrograph'] as const) {
      await expect(
        exportMicroSBOM(overlays, { encoding, size: 1 }).next(),
      ).rejects.toThrow(RangeError)
    }
  })
})

describe('exportMicroSBOM of overlays a document declares', () => {
  const build = async () => {
    const overlays = await withValues((await lockfileDocument(1, 2, false)).written, 1)
    return {
      micrograph: await exportedText(overlays, { encoding: 'micrograph' }),
      macrograph: await exportedText(overlays, { encoding: 'macrograph' }),
    }
  }
  let built: ReturnType<typeof build> | undefined
  const written = () => (built ??= build())
  const opens: [string, Open][] = [
    ['load', async registry => MicroSBOMOverlays.load((await written()).micrograph, identity, registry)],
    ['import', async registry => importMicroSBOM((await written()).macrograph, identity, registry)],
  ]
  for (const [read, open] of opens) {
    for (const grow of [false, true]) {
      for (const encoding of ['micrograph', 'macrograph'] as const) {
        it(`writes a ${encoding} after ${read}${grow ? ' and growth' : ''} as a registry that has them`, async () => {
          const expected = await exported(await open(GENERATED_REGISTRY), grow, encoding)
          expect(expected).toContain('test.lists')
          if (grow) {
            expect(expected).toContain(GUAVA)
          } else {
            expect(expected).toBe((await written())[encoding])
          }
          for (const registry of [MICRO_SBOM_OVERLAYS, PRODUCERS_AND_WORKSPACES]) {
            expect(await exported(await open(registry), grow, encoding)).toBe(expected)
          }
        })
      }
    }
  }
})
