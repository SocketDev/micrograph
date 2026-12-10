import { Worker } from 'node:worker_threads'

import type { ScenarioName } from './test-scenarios.js'

export type Isolated =
  | { kind: 'returned'; value: unknown; ms: number }
  | {
      kind: 'threw'
      error: string
      rule: string | undefined
      message: string
      ms: number
    }
  | { kind: 'timedOut'; ms: number }
  | { kind: 'outOfMemory' }
  | { kind: 'crashed'; message: string }

export type Limits = { ms?: number; heapMb?: number }

const WORKER = new URL('./test-isolation-worker.ts', import.meta.url)
const HOOKS = new URL('./test-isolation-hooks.ts', import.meta.url).href

/**
 * Runs a scenario in a worker of its own, so a hang, a deep stack or a heap
 * blown up by the input fails the test instead of the runner.
 */
export function isolated(
  scenario: ScenarioName,
  input: string,
  { ms = 10_000, heapMb = 256 }: Limits = {},
): Promise<Isolated> {
  return new Promise(resolve => {
    const worker = new Worker(WORKER, {
      workerData: { scenario, input },
      execArgv: ['--disable-warning=ExperimentalWarning', '--import', HOOKS],
      resourceLimits: { maxOldGenerationSizeMb: heapMb, stackSizeMb: 4 },
    })
    let settled = false
    const settle = (outcome: Isolated) => {
      if (!settled) {
        settled = true
        clearTimeout(timer)
        resolve(outcome)
        void worker.terminate()
      }
    }
    const timer = setTimeout(() => settle({ kind: 'timedOut', ms }), ms)
    worker.on('message', (report: Isolated) => settle(report))
    worker.on('error', error => {
      settle(
        'code' in error && error.code === 'ERR_WORKER_OUT_OF_MEMORY'
          ? { kind: 'outOfMemory' }
          : { kind: 'crashed', message: error.message },
      )
    })
    worker.on('exit', code => {
      settle({ kind: 'crashed', message: `the worker exited with ${code}` })
    })
  })
}
