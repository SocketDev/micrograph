import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

import { describe, expect, it } from 'vitest'

import { STRESS_EXPLAINED, stressOverlayQueries, stressQueries } from '../stress/stress-queries.js'
import { prepareConcurrency } from './concurrency.js'

// As the bench's ValuesBuilder::listed takes them: each value's path from its start to the next.
function isListed(value: unknown): boolean {
  if (typeof value !== 'object' || value === null || !('starts' in value) || !('paths' in value) || !('texts' in value)) {
    return false
  }
  const { starts, paths, texts } = value
  return (
    Array.isArray(starts) &&
    Array.isArray(paths) &&
    Array.isArray(texts) &&
    starts.length === texts.length + 1 &&
    starts[0] === 0 &&
    starts.at(-1) === paths.length
  )
}

describe('concurrency bench input', () => {
  it('writes the same document for a seed, with every overlay value and the stress mix', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'concurrency-'))
    try {
      const first = await prepareConcurrency(join(dir, 'a'), 300_000, 2)
      const again = await prepareConcurrency(join(dir, 'b'), 300_000, 2)
      expect(again.digest).toBe(first.digest)
      expect(readFileSync(join(dir, 'b', 'overlays.json'), 'utf8')).toBe(readFileSync(join(dir, 'a', 'overlays.json'), 'utf8'))
      const names = [...stressQueries(STRESS_EXPLAINED), ...stressOverlayQueries()].map(query => query.name)
      expect(first.queries).toEqual(names)
      const listed: unknown = JSON.parse(readFileSync(join(dir, 'a', 'overlays.json'), 'utf8'))
      expect(Array.isArray(listed)).toBe(true)
      const overlays: unknown[] = Array.isArray(listed) ? listed : []
      expect(overlays.length).toBeGreaterThan(0)
      for (const overlay of overlays) {
        expect(isListed(overlay)).toBe(true)
      }
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  })
})
