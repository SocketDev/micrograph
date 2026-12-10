import { describe, expect, it } from 'vitest'

import { FixedListIndex } from './int-list-index.js'

describe('FixedListIndex', () => {
  it('numbers lists in the order first interned, across growth', () => {
    const index = new FixedListIndex(2)
    for (let at = 0; at < 5000; at++) {
      expect(index.intern([at, at % 7])).toBe(at)
    }
    for (let at = 0; at < 5000; at++) {
      expect(index.intern([at, at % 7])).toBe(at)
      expect(index.find([at, at % 7])).toBe(at)
      expect(index.list(at)).toEqual([at, at % 7])
      expect(index.at(at, 1)).toBe(at % 7)
    }
    expect(index.size).toBe(5000)
  })

  it('finds no list of another width or of other values', () => {
    const index = new FixedListIndex(2)
    index.intern([1, 2])
    expect(index.find([1])).toBe(-1)
    expect(index.find([1, 2, 3])).toBe(-1)
    expect(index.find([1.5, 2])).toBe(-1)
    expect(index.find([2 ** 32 + 1, 2])).toBe(-1)
    expect(() => index.intern([1])).toThrow()
  })

  it('holds the one empty list at width 0', () => {
    const index = new FixedListIndex(0)
    expect(index.find([])).toBe(-1)
    expect(index.intern([])).toBe(0)
    expect(index.intern([])).toBe(0)
    expect(index.list(0)).toEqual([])
  })
})
