import { describe, expect, it } from 'vitest'

import { macrographText, richSBOMMacrograph } from './macrograph.js'
import { exportRichSBOM } from './rich-sbom-export.js'
import { RICH_SBOM_SPEC, isObject } from './document.js'
import {
  RichSBOMOverlays,
  composeRichSBOMOverlays,
} from '../overlay/overlay.js'
import { RICH_SBOM_OVERLAYS } from '../overlay/overlay-registry.js'
import {
  forEachGraphSubject,
  storeSubjectGraph,
} from '../overlay/subject-index.js'
import {
  EXPORT_EXAMPLES,
  randomDocuments,
} from '../testing/test-export-reference.js'
import { below, random } from '../testing/test-scenarios.js'
import { identity } from '../testing/test-utils.js'

import type { RichSBOMExportOptions } from './rich-sbom-export.js'
import type {
  GraphOverlayRegistry,
  RichSBOMOverlayValues,
  RichSBOMSubjectKind,
} from '../overlay/overlay-registry.js'
import type { Random } from '../testing/test-scenarios.js'

type Note = { [member: string]: unknown }

type Values = RichSBOMOverlayValues & {
  'test.note': Note
  'test.producer': Note
  'test.workspace': Note
  'test.member': Note
  'test.group': Note
  'test.use': Note
  'test.memberDependency': Note
  'test.package': Note
  'test.producerPackage': Note
}

const KINDS = [
  'producer',
  'workspace',
  'member',
  'group',
  'use',
  'memberDependency',
  'package',
  'producerPackage',
] as const satisfies readonly RichSBOMSubjectKind[]

const REGISTRY: GraphOverlayRegistry<Values> = {
  ...RICH_SBOM_OVERLAYS,
  'test.note': { body: true, isValue: isObject },
  'test.producer': { subject: 'producer', repeatable: false, isValue: isObject },
  'test.workspace': { subject: 'workspace', repeatable: false, isValue: isObject },
  'test.member': { subject: 'member', repeatable: true, isValue: isObject },
  'test.group': { subject: 'group', repeatable: false, isValue: isObject },
  'test.use': { subject: 'use', repeatable: true, isValue: isObject },
  'test.memberDependency': {
    subject: 'memberDependency',
    repeatable: false,
    isValue: isObject,
  },
  'test.package': {
    subject: 'package',
    repeatable: true,
    isValue: isObject,
    references: 'test.note',
  },
  'test.producerPackage': {
    subject: 'producerPackage',
    repeatable: false,
    isValue: isObject,
  },
}

function note(next: Random): Note {
  const text = 'x'.repeat(below(next, 90))
  return below(next, 2)
    ? { text, '10': below(next, 3), '9': [text, { b: 1, a: [] }] }
    : { id: `n${below(next, 3)}` }
}

async function withValues(
  doc: readonly unknown[],
  seed: number,
): Promise<RichSBOMOverlays<string, Values>> {
  const overlays = await RichSBOMOverlays.load(doc, identity, REGISTRY)
  const { store } = overlays
  const numbering = await store.numbering()
  const graph = storeSubjectGraph(store, numbering)
  const next = random(seed)
  for (const kind of KINDS) {
    await forEachGraphSubject(RICH_SBOM_SPEC, graph, kind, path => {
      if (below(next, 3)) {
        return
      }
      const nodes = path.map(position => numbering.node(position))
      overlays.set(`test.${kind}`, nodes, note(next))
    })
  }
  return overlays
}

async function text(
  overlays: RichSBOMOverlays<string, Values>,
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
  overlays: RichSBOMOverlays<string, Values>,
): Promise<string> {
  const chunks: string[] = []
  for await (const chunk of overlays.chunks()) {
    chunks.push(chunk)
  }
  return chunks.join('')
}

async function expectWhole(
  overlays: RichSBOMOverlays<string, Values>,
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
        await RichSBOMOverlays.load(await built.document(), identity, REGISTRY),
      )
    }
  })

  it('streams the macrograph it writes whole, on generated documents', async () => {
    const docs = await randomDocuments(20)
    for (const [at, doc] of docs.entries()) {
      await expectWhole(await withValues(doc, at + 1))
    }
  })

  it('streams two producers sharing a workspace', async () => {
    const [doc = []] = await randomDocuments(1)
    const other = doc.map(record =>
      isObject(record) && record['type'] === 'producer'
        ? { ...record, tool: 'other' }
        : record,
    )
    const composed = await composeRichSBOMOverlays(
      REGISTRY,
      identity,
      await withValues(doc, 1),
      await RichSBOMOverlays.load(other, identity, REGISTRY),
    )
    expect(
      (await richSBOMMacrograph(composed)).producers.length,
    ).toBeGreaterThan(1)
    await expectWhole(composed)
  })

  it('refuses a chunk that cannot hold a surrogate pair', async () => {
    const [doc = []] = await randomDocuments(1)
    const overlays = await withValues(doc, 1)
    for (const encoding of ['micrograph', 'macrograph'] as const) {
      await expect(
        exportRichSBOM(overlays, { encoding, size: 1 }).next(),
      ).rejects.toThrow(RangeError)
    }
  })
})
