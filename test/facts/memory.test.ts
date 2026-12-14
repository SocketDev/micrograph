import { afterEach, describe, expect, it } from 'vitest'

import { exportMicroSBOM, importMicroSBOM } from '@socketsecurity/micrograph/fact-document'
import { microSBOMBuilder } from '@socketsecurity/micrograph/micro-sbom-facts'

import { GraphBudgetError } from '@socketsecurity/micrograph/graph-errors'

import { NATIVE } from '../helpers/test-query.js'

const INITIAL = NATIVE.engineMemory().limit

afterEach(() => NATIVE.setEngineMemoryLimit(INITIAL))

async function written(): Promise<string> {
  const b = microSBOMBuilder()
  const workspace = b.producer({ tool: 'example' }).workspace()
  const app = workspace.member('.').root()
  app.group('main').direct(workspace.dependency('alpha@1.0.0'))
  await workspace.commit()
  return exportMicroSBOM(await b.finish())
}

describe('the fact builder and documents in engine memory', () => {
  it('draw what they hold', async () => {
    const before = NATIVE.engineMemory().used
    const text = await written()
    const document = await importMicroSBOM(text)
    expect(NATIVE.engineMemory().used).toBeGreaterThan(before)
    expect(await exportMicroSBOM(document)).toBe(text)
  })

  it('refuse a builder, a commit and an import past the limit', async () => {
    const text = await written()
    const b = microSBOMBuilder()
    const workspace = b.producer({ tool: 'example' }).workspace()
    workspace.member('.').root()
    const limit = NATIVE.engineMemory().used
    NATIVE.setEngineMemoryLimit(limit)
    const refused = new GraphBudgetError('engineMemory', limit)
    expect(() => microSBOMBuilder()).toThrow(refused)
    await expect(workspace.commit()).rejects.toThrow(refused)
    await expect(importMicroSBOM(text)).rejects.toThrow(refused)
  })
})
