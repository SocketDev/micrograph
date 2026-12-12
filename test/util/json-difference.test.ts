import { describe, expect, it } from 'vitest'

import { firstDifference } from '../../src/util/json-difference.js'
import { GRAPH_MAX_DEPTH } from '../../src/util/i-json.js'

describe('firstDifference', () => {
  it('finds where a value nested past the document limit differs from a scalar', () => {
    let deep: unknown = 1
    for (let level = 0; level <= GRAPH_MAX_DEPTH; level++) {
      deep = [deep]
    }
    expect(firstDifference({ x: deep }, { x: 1 })).toBe('/x')
    expect(firstDifference({ x: [] }, { x: {} })).toBe('/x')
    expect(firstDifference({ x: -0 }, { x: 0 })).toBeUndefined()
  })
})
