import { parentPort, workerData } from 'node:worker_threads'

import { SCENARIOS, isScenarioName, ruleOf } from './test-scenarios.js'

import type { Isolated } from './test-isolation.js'

const request: unknown = workerData
const report = (outcome: Isolated) => parentPort?.postMessage(outcome)

if (
  typeof request !== 'object' ||
  request === null ||
  !('scenario' in request) ||
  !('input' in request) ||
  !isScenarioName(request.scenario) ||
  typeof request.input !== 'string'
) {
  report({ kind: 'crashed', message: 'No scenario to run' })
} else {
  const started = performance.now()
  const ms = () => Math.round(performance.now() - started)
  try {
    const input: unknown = JSON.parse(request.input)
    const value = await SCENARIOS[request.scenario](input)
    report({ kind: 'returned', value, ms: ms() })
  } catch (error) {
    report({
      kind: 'threw',
      error: error instanceof Error ? error.constructor.name : typeof error,
      rule: ruleOf(error),
      message: error instanceof Error ? error.message : String(error),
      ms: ms(),
    })
  }
}
