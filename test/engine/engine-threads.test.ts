import { readFile } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'

import { afterEach, describe, expect, it } from 'vitest'

import { MICRO_SBOM_SPEC } from '../../src/format/document.js'
import specJson from '../../src/format/micro-sbom-spec.json' with { type: 'json' }
import { GraphQueryEngine, Q } from '../../src/query/graph-query.js'
import { documentOf } from '../helpers/test-record-list.js'
import { ENGINE, nodeScript } from '../helpers/test-process.js'
import { NATIVE, documentText } from '../helpers/test-query.js'
import { dependencyLayers } from '../helpers/test-utils.js'

import type { GraphQueryResult } from '../../src/query/graph-query.js'

const PACKAGE = fileURLToPath(new URL('../../package.json', import.meta.url))
const INITIAL = NATIVE.engineThreads().threads
// 2^100 paths to the deepest dependency: listing them fails `memory` past `SLOW_MEMORY`, after a fixed amount of work.
const TEXT = documentText(documentOf(MICRO_SBOM_SPEC, dependencyLayers(100)))
const DEEPEST = Q.named('package', 'id', 'x@1').listers('subject', 'dependency')
const SLOW = Q.paths('group', Q.nodes('dependencyGroup'), DEEPEST).shortest(100_000)
const SLOW_MEMORY = 64e6

function slow(engine = new GraphQueryEngine(MICRO_SBOM_SPEC, TEXT)): Promise<GraphQueryResult> {
  return engine.run(engine.compile(SLOW), { budget: Infinity, memoryLimit: SLOW_MEMORY })
}

function turn(): Promise<void> {
  return new Promise(resolve => setImmediate(resolve))
}

async function until(holds: () => boolean): Promise<void> {
  while (!holds()) {
    await new Promise(resolve => setTimeout(resolve, 1))
  }
}

// The most calls the engine's threads ran at once while `work` was pending.
async function mostRunning(work: Promise<unknown>): Promise<number> {
  let pending = true
  const settled = work.finally(() => {
    pending = false
  })
  let most = 0
  while (pending) {
    most = Math.max(most, NATIVE.engineThreads().running)
    await turn()
  }
  await settled
  return most
}

const IDLE = `
const { once } = require('node:events')
const { Worker } = require('node:worker_threads')
const [path, spec, document, query] = process.argv.slice(1)
const native = require(path)
const IN_WORKER = \`
const { parentPort, workerData } = require('node:worker_threads')
const native = require(workerData.path)
const engine = new native.NativeEngine(new native.NativeSpec(workerData.spec), new TextEncoder().encode(workerData.document), false, [], {})
engine.start(workerData.query, [], '{"memoryLimit":${SLOW_MEMORY}}').then(cursor => cursor.next())
// Text that takes a while to read, so the worker ends while threads read its bytes and more calls wait.
const text = new TextEncoder().encode('[' + '0,'.repeat(1e7) + '0]')
const spec = new native.NativeSpec(workerData.spec)
for (let i = 0; i < 4; i++) native.coreProblemsOf(spec, text).catch(() => {})
parentPort.postMessage('started')
\`
;(async () => {
  native.setEngineThreads(2)
  const engine = new native.NativeEngine(new native.NativeSpec(spec), new TextEncoder().encode(document), false, [], {})
  const chunk = await (await engine.start(query, [], '{"memoryLimit":${SLOW_MEMORY}}')).next()
  console.log(JSON.parse(chunk.json).error.kind)
  engine.close()
  const worker = new Worker(IN_WORKER, { eval: true, workerData: { path, spec, document, query } })
  await once(worker, 'message')
  await worker.terminate()
  console.log(native.engineThreads().threads)
})()
`

describe('engine threads', () => {
  afterEach(() => {
    NATIVE.setEngineThreads(INITIAL)
  })

  it('run queries apart from the JS thread and the threads its I/O uses', async () => {
    NATIVE.setEngineThreads(2)
    // Thrice libuv's threads, which fs calls share: queued there, a read would wait for two thirds of them.
    const queries = 3 * Number(process.env['UV_THREADPOOL_SIZE'] ?? 4)
    let answered = 0
    const running = Array.from({ length: queries }, () => slow().then(() => answered++))
    await until(() => NATIVE.engineThreads().queued > 0)
    const [timer, read] = await Promise.all([
      new Promise(resolve => setTimeout(resolve, 0)).then(() => answered),
      readFile(PACKAGE).then(() => answered),
    ])
    await Promise.all(running)
    expect(timer).toBeLessThan(queries / 3)
    expect(read).toBeLessThan(queries / 3)
  })

  it('run two engines’ queries at once, and one engine’s in turn', async () => {
    NATIVE.setEngineThreads(2)
    expect(await mostRunning(Promise.all([slow(), slow()]))).toBe(2)
    const engine = new GraphQueryEngine(MICRO_SBOM_SPEC, TEXT)
    expect(await mostRunning(Promise.all([slow(engine), slow(engine)]))).toBe(1)
    NATIVE.setEngineThreads(1)
    expect(await mostRunning(Promise.all([slow(), slow()]))).toBe(1)
  })

  it('take effect at once for calls already waiting', async () => {
    NATIVE.setEngineThreads(1)
    const engines = [0, 1, 2].map(() => new GraphQueryEngine(MICRO_SBOM_SPEC, TEXT))
    const runs = Promise.all(engines.map(engine => slow(engine)))
    await until(() => NATIVE.engineThreads().queued === 2)
    NATIVE.setEngineThreads(3)
    expect(await mostRunning(runs)).toBe(3)
  })

  it('refuse a number of threads that is not a whole number from 1', () => {
    for (const threads of [0, -1, 1.5, Number.NaN, Infinity, 2 ** 32]) {
      expect(() => NATIVE.setEngineThreads(threads), String(threads)).toThrow(/whole number from 1/)
    }
    expect(NATIVE.engineThreads().threads).toBe(INITIAL)
  })

  it('keep the time and memory limits', async () => {
    const engine = new GraphQueryEngine(MICRO_SBOM_SPEC, TEXT)
    const plan = engine.compile(SLOW)
    expect(await engine.run(plan, { budget: Infinity, timeLimitMs: 1 })).toMatchObject({ ok: false, error: { kind: 'time' } })
    const memory = await engine.run(plan, { budget: Infinity, memoryLimit: 1e6 })
    expect(memory).toMatchObject({ ok: false, error: { kind: 'memory' } })
    expect(memory.stats.held).toBeLessThanOrEqual(1e6)
  })

  it('refuse a call waiting for a thread once its engine closes', async () => {
    NATIVE.setEngineThreads(1)
    const running = slow()
    const closed = new GraphQueryEngine(MICRO_SBOM_SPEC, TEXT)
    const waiting = closed.run(closed.compile(SLOW))
    await until(() => NATIVE.engineThreads().queued === 1)
    closed.close()
    await expect(waiting).rejects.toThrow(/closed/)
    expect((await running).ok).toBe(false)
    expect(closed.heldBytes()).toMatchObject({ records: 0, index: 0, overlays: 0 })
  })

  it('let the process exit with idle threads, and a worker end with its calls running or queued', { timeout: 30_000 }, async () => {
    const engine = new GraphQueryEngine(MICRO_SBOM_SPEC, TEXT)
    const query = JSON.stringify(engine.compile(SLOW).node)
    const document = new TextDecoder().decode(TEXT)
    const { stderr, ...run } = await nodeScript(IDLE, ENGINE, JSON.stringify(specJson), document, query)
    expect(run, stderr).toEqual({ code: 0, signal: null, stdout: 'memory\n2\n' })
  })
})
