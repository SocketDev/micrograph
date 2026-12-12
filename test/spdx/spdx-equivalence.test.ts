import { describe, expect, it } from 'vitest'

import { SPDX_DOCUMENTS, SPDX_FULL, SPDX_ROOT_ONLY, reorderedSPDX } from '../helpers/test-spdx.js'
import { spdxDifference } from '../../src/spdx/spdx-equivalence.js'

describe('spdxDifference', () => {
  it('leaves out the order of every list, and empty lists', () => {
    for (const [name, json] of SPDX_DOCUMENTS) {
      expect([name, spdxDifference(json, reorderedSPDX(json))]).toEqual([name, undefined])
    }
  })

  it('names where a document differs otherwise', () => {
    const cases: [unknown, string][] = [
      [{ ...SPDX_ROOT_ONLY, name: 'other' }, '/name'],
      [{ ...SPDX_ROOT_ONLY, comment: 'new' }, '/comment'],
      [{ ...SPDX_ROOT_ONLY, packages: [] }, '/packages'],
      [{ ...SPDX_ROOT_ONLY, relationships: [] }, '/relationships'],
      [{ ...SPDX_ROOT_ONLY, creationInfo: { created: '2000-01-01T00:00:00Z', creators: ['Tool: example-1.0'] } }, '/creationInfo/creators'],
      [{ ...SPDX_ROOT_ONLY, 'a/b~c': [1] }, '/a~1b~0c'],
    ]
    for (const [changed, at] of cases) {
      expect(spdxDifference(SPDX_ROOT_ONLY, changed)).toBe(at)
    }
  })

  it('counts a list’s repeated elements', () => {
    const relationships = SPDX_FULL['relationships']
    if (!Array.isArray(relationships)) {
      throw new Error('No relationships')
    }
    const seen = new Set<string>()
    const once = {
      ...SPDX_FULL,
      relationships: relationships.filter(relationship => {
        const text = JSON.stringify(relationship)
        const first = !seen.has(text)
        seen.add(text)
        return first
      }),
    }
    expect(spdxDifference(SPDX_FULL, once)).toBe('/relationships')
  })

  it('refuses a document holding a value JSON cannot', () => {
    expect(() => spdxDifference({ a: Number.NaN }, {})).toThrow(TypeError)
  })
})
