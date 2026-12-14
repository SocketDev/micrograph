import { FACTS_SBOM_SPEC, isObject } from '../../src/format/document.js'
import { exportFactsSBOM } from '../../src/format/facts-sbom-export.js'
import {
  FactsSBOMOverlays,
  composeFactsSBOMOverlays,
} from '../../src/overlay/overlay.js'
import { FACTS_SBOM_OVERLAY_DECLARATIONS, defineGraphOverlayRegistry } from '../../src/overlay/overlay-registry.js'
import {
  forEachGraphSubject,
  storeSubjectGraph,
} from '../../src/overlay/subject-index.js'
import { randomDocuments } from './test-export-reference.js'
import { below, random } from './test-scenarios.js'
import { identity, factsSBOMOf } from './test-utils.js'
import { withUnresolved } from './test-walk-reference.js'

import type { FactsSBOMExportOptions } from '../../src/format/facts-sbom-export.js'
import type { GraphOverlayValues, FactsSBOMSubjectKind } from '../../src/overlay/overlay-registry.js'
import type { Random } from './test-scenarios.js'
import type { JsonValue } from '../../src/util/canonical-json.js'

type Note = { readonly [member: string]: JsonValue }

const KINDS = [
  'producer',
  'workspace',
  'member',
  'group',
  'use',
  'memberDependency',
  'package',
  'producerPackage',
] as const satisfies readonly FactsSBOMSubjectKind[]

export const GENERATED_REGISTRY = defineGraphOverlayRegistry({
  ...FACTS_SBOM_OVERLAY_DECLARATIONS,
  'test.note': { shared: true, value: { type: 'json' } },
  'test.producer': { subject: 'producer', repeatable: false, value: { type: 'json' } },
  'test.workspace': { subject: 'workspace', repeatable: false, value: { type: 'json' } },
  'test.member': { subject: 'member', repeatable: true, value: { type: 'json' } },
  'test.group': { subject: 'group', repeatable: false, value: { type: 'json' } },
  'test.use': { subject: 'use', repeatable: true, value: { type: 'json' } },
  'test.memberDependency': {
    subject: 'memberDependency',
    repeatable: false,
    value: { type: 'json' },
  },
  'test.package': {
    subject: 'package',
    repeatable: true,
    value: { type: 'shared', name: 'test.note', value: { type: 'json' } },
  },
  'test.producerPackage': {
    subject: 'producerPackage',
    repeatable: false,
    value: { type: 'json' },
  },
  'test.lists': {
    subject: 'producerPackage',
    repeatable: false,
    value: {
      type: 'object',
      properties: {
        notes: { type: 'list', items: { type: 'shared', name: 'test.note', value: { type: 'json' } } },
        lines: { type: 'list', items: { type: 'natural' } },
      },
    },
  },
})

export type GeneratedValues = GraphOverlayValues<typeof GENERATED_REGISTRY>

function note(next: Random): Note {
  const text = 'x'.repeat(below(next, 90))
  return below(next, 2)
    ? { text, '10': below(next, 3), '9': [text, { b: 1, a: [] }] }
    : { id: `n${below(next, 3)}` }
}

/** `doc` with values on about a third of its subjects of each kind. */
export async function withValues(
  doc: unknown,
  seed: number,
): Promise<FactsSBOMOverlays<string, GeneratedValues>> {
  const overlays = await FactsSBOMOverlays.load(JSON.stringify(factsSBOMOf(doc)), identity, GENERATED_REGISTRY)
  const { store } = overlays
  const numbering = await store.numbering()
  const graph = storeSubjectGraph(store, numbering)
  const next = random(seed)
  for (const kind of KINDS) {
    await forEachGraphSubject(FACTS_SBOM_SPEC, graph, kind, path => {
      if (below(next, 3)) {
        return
      }
      const nodes = path.map(position => numbering.node(position))
      overlays.set(`test.${kind}`, nodes, note(next))
    })
  }
  // Lists long enough to chunk, of shared values and of plain ones.
  await forEachGraphSubject(FACTS_SBOM_SPEC, graph, 'producerPackage', path => {
    if (below(next, 2)) {
      return
    }
    const nodes = path.map(position => numbering.node(position))
    overlays.set('test.lists', nodes, {
      notes: Array.from({ length: below(next, 40) }, () => note(next)),
      lines: Array.from({ length: below(next, 400) }, () => below(next, 1e12)),
    })
  })
  return overlays
}

function withUnreached(doc: readonly unknown[]): unknown[] {
  const first = doc.findIndex(
    record => isObject(record) && record['type'] === 'dependency',
  )
  return doc.map(record =>
    isObject(record) && record['type'] === 'workspace' && first >= 0
      ? { ...record, unreached: [first] }
      : record,
  )
}

/**
 * Documents of random cyclic modules, with replacements, some with
 * unresolved dependencies, some with an unreached one.
 */
export function generatedDocuments(count: number): Promise<unknown[][]> {
  return randomDocuments(count, (doc, seed) => {
    const varied = seed % 3 ? doc : withUnresolved(doc)
    return seed % 4 < 2 ? varied : withUnreached(varied)
  })
}

/** `doc`'s graph under two producers, which share its workspaces. */
export async function twoProducers(
  doc: readonly unknown[],
  seed: number,
): Promise<FactsSBOMOverlays<string, GeneratedValues>> {
  const other = doc.map(record =>
    isObject(record) && record['type'] === 'producer'
      ? { ...record, tool: 'other' }
      : record,
  )
  return composeFactsSBOMOverlays(
    GENERATED_REGISTRY,
    identity,
    [await withValues(doc, seed), await withValues(other, seed + 1)],
  )
}

export async function exportedText<P, Values>(
  overlays: FactsSBOMOverlays<P, Values>,
  options: FactsSBOMExportOptions,
): Promise<string> {
  const chunks: string[] = []
  for await (const chunk of exportFactsSBOM(overlays, options)) {
    chunks.push(chunk)
  }
  return chunks.join('')
}
