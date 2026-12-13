import { beforeAll, describe, expect, it } from 'vitest'
import { engine } from '../../src/engine/engine.js'
import { MICRO_SBOM_SPEC } from '../../src/format/document.js'
import { MICRO_SBOM_BUILT_INS } from '../../src/format/micro-sbom-built-ins.js'
import { nativeOverlayRegistries } from '../../src/overlay/document-overlays.js'
import { graphDeclarationRecords } from '../../src/overlay/overlay-declarations.js'
import { Q } from '../../src/query/graph-query.js'
import { CORPUS_REGISTRIES, compactDocument, corpusLines, field, readCorpus } from '../helpers/test-corpus.js'
import { lockfileDeclaredOf } from '../helpers/test-lockfile.js'
import { documentText } from '../helpers/test-query.js'
import { identity } from '../helpers/test-utils.js'

import { MicroSBOMStore } from '../../src/store/store.js'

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

// One engine thread, busy with a long call, keeps the read queued until the host has overwritten its arrays.
async function queuedBehindLongCall<T>(read: () => Promise<T>, overwrite: () => void): Promise<T> {
  const threads = native.engineThreads().threads
  native.setEngineThreads(1)
  try {
    const blocking = native.coreProblemsOf(spec, padded().bytes)
    const reading = read()
    overwrite()
    const [, done] = await Promise.all([blocking, reading])
    return done
  } finally {
    native.setEngineThreads(threads)
  }
}

let store: MicroSBOMStore<string>
beforeAll(async () => {
  ;({ store } = await MicroSBOMStore.load(padded().bytes, identity))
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
    const declarations = graphDeclarationRecords(MICRO_SBOM_SPEC, [
      ['x', { subject: 'package', repeatable: false, value: { type: 'natural' } }],
    ])
    const counts = JSON.stringify(Q.countBy(Q.subjects('package'), 'x').node)
    const read = await native.engineOf(spec, new TextEncoder().encode(text), true, [], {})
    read.overlayDeclarations(declarations)
    const starts = Uint32Array.from([0, 1, 2])
    const paths = Int32Array.from([0, 1])
    await queuedBehindLongCall(
      () => read.overlayValues('x', starts, paths, ['1', '2']),
      () => {
        new Uint8Array(starts.buffer.transfer()).fill(0xff)
        new Uint8Array(paths.buffer.transfer()).fill(0xff)
      },
    )
    read.compile(counts, null)
    const cursor = await read.start(counts, [], '{}')
    const chunks: unknown[] = []
    let chunk: { readonly chunk: string } = JSON.parse((await cursor.next()).json)
    while (chunk.chunk !== 'end') {
      chunks.push(chunk)
      chunk = JSON.parse((await cursor.next()).json)
    }
    expect(chunks).toEqual([
      { chunk: 'items', value: { sort: 'countBy', counts: [{ count: 1, key: 1 }, { count: 1, key: 2 }, { none: 3 }] } },
    ])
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
    const paths = Int32Array.from(flat)
    const read = await queuedBehindLongCall(
      () => problems(paths),
      () => new Uint8Array(paths.buffer.transfer()).fill(0),
    )
    expect(read).toEqual(await problems(Int32Array.from(flat)))
  })
})
