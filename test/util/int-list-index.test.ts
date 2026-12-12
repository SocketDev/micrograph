import { describe, expect, it } from 'vitest'

import { FixedListIndex, IdTable } from '../../src/util/int-list-index.js'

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

  it('forgets the lists past a size and numbers new ones from it', () => {
    const index = new FixedListIndex(2)
    for (let at = 0; at < 3000; at++) {
      index.intern([at, at % 7])
    }
    index.truncate(1000)
    expect(index.size).toBe(1000)
    for (let at = 0; at < 1000; at++) {
      expect(index.find([at, at % 7])).toBe(at)
    }
    expect(index.find([1000, 1000 % 7])).toBe(-1)
    expect(index.intern([2000, 2000 % 7])).toBe(1000)
    expect(() => index.truncate(1002)).toThrow()
  })

  it('holds the one empty list at width 0', () => {
    const index = new FixedListIndex(0)
    expect(index.find([])).toBe(-1)
    expect(index.intern([])).toBe(0)
    expect(index.intern([])).toBe(0)
    expect(index.list(0)).toEqual([])
  })
})

describe('IdTable', () => {
  it('finds each id it holds after others in its run are removed', () => {
    const table = new IdTable()
    const hashOf = (id: number) => 1020 + (id % 6)
    for (let id = 0; id < 400; id++) {
      table.insert(id, hashOf(id))
    }
    for (let id = 0; id < 400; id += 3) {
      table.remove(id, hashOf(id))
    }
    table.remove(400, hashOf(400))
    for (let id = 0; id < 400; id++) {
      const found = table.find(hashOf(id), held => held === id)
      expect(found).toBe(id % 3 ? id : undefined)
    }
  })
})
