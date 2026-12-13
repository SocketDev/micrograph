import { beforeAll, describe, expect, it } from 'vitest'
import { engine } from '../../src/engine/engine.js'
import { MICRO_SBOM_SPEC } from '../../src/format/document.js'
import { MICRO_SBOM_BUILT_INS } from '../../src/format/micro-sbom-built-ins.js'
import { nativeOverlayRegistries } from '../../src/overlay/document-overlays.js'
import { CORPUS_REGISTRIES, compactDocument, corpusLines, field, readCorpus } from '../helpers/test-corpus.js'
import { lockfileDeclaredOf } from '../helpers/test-lockfile.js'
import { documentText } from '../helpers/test-query.js'
import { newStore } from '../helpers/test-utils.js'

import type { MicroSBOMStore } from '../../src/store/store.js'

const native = engine()
const spec = MICRO_SBOM_SPEC.native
const registries = () => nativeOverlayRegistries(MICRO_SBOM_SPEC, CORPUS_REGISTRIES['micro-sbom'], MICRO_SBOM_BUILT_INS)
const text = compactDocument(readCorpus('documents/spec-example.json'))

// Leading whitespace keeps the engine reading long after the call returns.
const PADDING = 16 << 20

function padded(): { readonly bytes: Uint8Array; readonly buffer: ArrayBuffer } {
  const body = new TextEncoder().encode(text)
  const buffer = new ArrayBuffer(PADDING + body.length)
  const bytes = new Uint8Array(buffer)
  bytes.fill(0x20, 0, PADDING)
  bytes.set(body, PADDING)
  return { bytes, buffer }
}

let store: MicroSBOMStore<string>
beforeAll(async () => {
  store = newStore()
  await store.loadWritten(padded().bytes)
})

const reads: [string, (bytes: Uint8Array) => Promise<unknown>][] = [
  ['coreProblemsOf', bytes => native.coreProblemsOf(spec, bytes)],
  ['recordsOf', bytes => native.recordsOf(spec, bytes)],
  ['engineOf', bytes => native.engineOf(spec, bytes, false, [], {}).then(read => read.heldBytes())],
  ['extensionProblemsOf', bytes => native.extensionProblemsOf(spec, bytes, [])],
  ['documentOverlaysOf', bytes => native.documentOverlaysOf(spec, bytes, ...registries())],
  ['validateOf', bytes => native.validateOf(spec, bytes, ...registries(), { lockfileForm: true })],
  [
    'loadOverlaysOf',
    bytes =>
      native
        .loadOverlaysOf(store.native, store.size, bytes, ...registries(), {})
        .then(loaded => ({ overlays: loaded.overlays(), owners: loaded.owners(), declarations: loaded.declarations() })),
  ],
  [
    'NativeStore.load',
    bytes => {
      const into = new native.NativeStore(spec)
      return into.load(bytes).then(() => into.size)
    },
  ],
  [
    'NativeStore.addDocument',
    bytes => {
      const into = new native.NativeStore(spec)
      return into.addDocument(bytes, false).then(() => into.size)
    },
  ],
]

describe('a host buffer', () => {
  it.each(reads)('is read by %s as given, though the host detaches and overwrites it', async (_, read) => {
    const { bytes, buffer } = padded()
    const reading = read(bytes)
    new Uint8Array(buffer.transfer()).fill(0x20)
    expect(await reading).toEqual(await read(padded().bytes))
  })

  it('is read by overlayValues as given, though the host detaches and overwrites it', async () => {
    const read = await native.engineOf(spec, padded().bytes, true, [], {})
    const buffer = new ArrayBuffer(3 * Uint32Array.BYTES_PER_ELEMENT)
    const starts = new Uint32Array(buffer)
    starts.set([0, 1, 2])
    const reading = read.overlayValues('x', starts, Int32Array.from([0, 0]), ['1', '2'])
    new Uint8Array(buffer.transfer()).fill(0xff)
    await expect(reading).resolves.toBeUndefined()
  })

  it('is read by extensionProblemsOf as overlay paths, though the host detaches and overwrites it', async () => {
    const line = corpusLines('format/lockfile-form.jsonl').find(line => field(line, 'name') === 'modules-2')
    const declared = lockfileDeclaredOf(line)
    if (!declared) {
      throw new Error('modules-2 declares no paths')
    }
    const document = documentText(field(line, 'document'))
    const flat = declared.paths.flat()
    const problems = (paths: Int32Array) =>
      native.extensionProblemsOf(spec, document, [{ name: declared.name, subject: declared.subject, paths }])
    const buffer = new ArrayBuffer(flat.length * Int32Array.BYTES_PER_ELEMENT)
    const paths = new Int32Array(buffer)
    paths.set(flat)
    const reading = problems(paths)
    new Uint8Array(buffer.transfer()).fill(0)
    expect(await reading).toEqual(await problems(Int32Array.from(flat)))
  })
})
