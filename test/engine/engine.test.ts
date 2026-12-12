import { execFile } from 'node:child_process'
import { fileURLToPath } from 'node:url'

import { describe, expect, it } from 'vitest'

import specJson from '../../src/format/micro-sbom-spec.json' with { type: 'json' }
import { GRAPH_QUERY_NATIVE_VERSION } from '../../src/query/graph-query-native.js'
import { engine } from '../../src/engine/engine.js'

const ENGINE = fileURLToPath(new URL('../../target/micrograph-native.node', import.meta.url))

const IN_WORKER = `
const { parentPort, workerData } = require('node:worker_threads')
const native = require(workerData.engine)
const spec = new native.NativeSpec(workerData.spec)
native.coreProblemsOf(spec, new TextEncoder().encode('{}')).then(() => parentPort.postMessage(native.version()))
`

const IN_TURN = `
const { once } = require('node:events')
const { basename } = require('node:path')
const { Worker } = require('node:worker_threads')
const [engine, spec] = process.argv.slice(1)
const loaded = () => process.report.getReport().sharedObjects.some(path => basename(path) === basename(engine))
;(async () => {
  for (let at = 0; at < 4; at++) {
    const worker = new Worker(${JSON.stringify(IN_WORKER)}, { eval: true, workerData: { engine, spec } })
    worker.on('message', console.log)
    await once(worker, 'exit')
    console.log(loaded())
  }
})()
`

type Exit = { code: number | string | null; signal: string | null; stdout: string; stderr: string }

describe('engine', () => {
  it('loads once', () => {
    expect(engine().version()).toBe(GRAPH_QUERY_NATIVE_VERSION)
    expect(engine()).toBe(engine())
  })

  // Only workers load the engine, and its allocator's thread destructors outlive them, so
  // it must stay loaded (napi-build links -z nodelete on glibc; dyld keeps images with
  // thread-local variables). A process of its own, so a crash fails the test, not the runner.
  it('loads in worker threads that come and go', { timeout: 30_000 }, async () => {
    const { stderr, ...run } = await new Promise<Exit>(resolve => {
      execFile(
        process.execPath,
        ['-e', IN_TURN, ENGINE, JSON.stringify(specJson)],
        { encoding: 'utf8', timeout: 20_000 },
        (error, stdout, stderr) => resolve({ code: error ? (error.code ?? null) : 0, signal: error?.signal ?? null, stdout, stderr }),
      )
    })
    expect(run, stderr).toEqual({ code: 0, signal: null, stdout: `${GRAPH_QUERY_NATIVE_VERSION}\ntrue\n`.repeat(4) })
  })
})
