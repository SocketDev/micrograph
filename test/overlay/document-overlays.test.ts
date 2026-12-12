import { describe, expect, it } from 'vitest'
import { MICRO_SBOM_SPEC } from '../../src/format/document.js'
import { MICRO_SBOM_BUILT_INS } from '../../src/format/micro-sbom-built-ins.js'
import { compactDocument, readCorpus } from '../helpers/test-corpus.js'
import { engine } from '../../src/engine/engine.js'
import { MicroSBOMStore } from '../../src/store/store.js'
import { identity } from '../helpers/test-utils.js'
import { graphDocumentOverlays, nativeOverlayRegistry } from '../../src/overlay/document-overlays.js'
import { MICRO_SBOM_OVERLAYS, graphOverlaySpecs } from '../../src/overlay/overlay-registry.js'

import type { GraphValueType } from '../../src/graph/graph-spec.js'
import type { GraphOverlayRegistry } from '../../src/overlay/overlay-registry.js'

const DOCUMENT = new TextEncoder().encode(compactDocument(readCorpus('documents/spec-example.json')))

const accepted = (value: unknown): value is unknown => value !== undefined

function registryOf(value: GraphValueType, repeatable: boolean): GraphOverlayRegistry<{ 'example.label': unknown }> {
  return { 'example.label': { subject: 'package', repeatable, value, isValue: accepted } }
}

describe('graphDocumentOverlays', () => {
  it('reads a registry using two named types of one name', async () => {
    const t = (value: GraphValueType): GraphValueType => ({ type: 'ref', name: 'T', value })
    const registry = registryOf(
      {
        type: 'object',
        properties: new Map([
          ['a', t({ type: 'natural' })],
          ['b', { type: 'ref', name: 'A', value: t({ type: 'string' }) }],
        ]),
        required: [],
      },
      false,
    )
    const listed = await graphDocumentOverlays(MICRO_SBOM_SPEC, DOCUMENT, registry, MICRO_SBOM_BUILT_INS)
    expect(listed.overlays.map(({ name }) => name)).toEqual(['declarations', 'definedAt', 'environment', 'producer'])
  })

  it('refuses a registry whose single-valued overlay holds a union', async () => {
    const registry = registryOf(
      { type: 'union', alternatives: new Map<string, GraphValueType>([['a', { type: 'string' }], ['b', { type: 'natural' }]]) },
      false,
    )
    await expect(graphDocumentOverlays(MICRO_SBOM_SPEC, DOCUMENT, registry, MICRO_SBOM_BUILT_INS)).rejects.toThrow(
      'example.label is declared single-valued with a union for its value',
    )
  })
})

describe('NativeHeld', () => {
  const held = async () => {
    const native = engine()
    const store = new MicroSBOMStore(identity)
    const before = store.native.mark()
    const numbering = await store.loadWritten(JSON.parse(new TextDecoder().decode(DOCUMENT)))
    const nodeOf = (kind: string) => numbering.tableOf(MICRO_SBOM_SPEC.kindIndex.get(kind) ?? -1)[0] ?? -1
    const values = new native.NativeHeld(
      store.native,
      nativeOverlayRegistry(MICRO_SBOM_SPEC, MICRO_SBOM_OVERLAYS, () => graphOverlaySpecs(MICRO_SBOM_OVERLAYS)),
      nativeOverlayRegistry(MICRO_SBOM_SPEC, MICRO_SBOM_BUILT_INS, () => [...MICRO_SBOM_BUILT_INS]),
    )
    return { store, before, values, workspace: Int32Array.of(nodeOf('producer'), nodeOf('workspace')) }
  }

  it('writes the values set', async () => {
    const { values, workspace } = await held()
    values.set('environment', workspace, '{"node":"24"}')
    expect(await values.document()).toContain('{"e":[[0]],"n":"environment","s":[0],"u":1},{"e":["node"],"n":"environment//key","s":[],"u":1}')
  })

  it('refuses a second value of a single-valued overlay', async () => {
    const { values, workspace } = await held()
    values.set('environment', workspace, '{"node":"24"}')
    expect(() => values.set('environment', workspace, '{"node":"22"}')).toThrow('has two values for one workspace')
  })

  it('refuses once the store rolls back nodes a value names', async () => {
    const { store, before, values, workspace } = await held()
    values.set('environment', workspace, '{"node":"24"}')
    store.native.rollBack(before)
    await expect(values.document()).rejects.toThrow('The store rolled back nodes overlay values name')
  })
})
