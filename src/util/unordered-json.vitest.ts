import { describe, expect, it } from 'vitest'

import { rankUnordered } from './unordered-json.js'

import type { JsonValue } from './canonical-json.js'

function same(a: JsonValue, b: JsonValue): boolean {
  const [x, y] = rankUnordered([a, b])
  return x?.rank === y?.rank
}

describe('rankUnordered', () => {
  it('ranks values alike that differ only in the order of their lists', () => {
    expect(same({ a: [1, [2, 3], { b: [4, 5] }] }, { a: [{ b: [5, 4] }, [3, 2], 1] })).toBe(true)
    expect(same([[1, 2], [3]], [[3], [2, 1]])).toBe(true)
  })

  it('reads an empty list as an absent member', () => {
    expect(same({ a: 1, b: [] }, { a: 1 })).toBe(true)
    expect(same({ a: [[]] }, { a: [] })).toBe(false)
  })

  it('tells apart what differs, repeats included', () => {
    expect(same([1, 1, 2], [1, 2, 2])).toBe(false)
    expect(same([1, 1], [1])).toBe(false)
    expect(same({ a: [1] }, { a: 1 })).toBe(false)
    expect(same({ a: '1' }, { a: 1 })).toBe(false)
    expect(same({ a: [{ b: 1 }, { b: 2 }] }, { a: [{ b: 1 }, { b: 3 }] })).toBe(false)
    expect(same([[1, 2], [3, 4]], [[1, 3], [2, 4]])).toBe(false)
  })

  it('gives each value one canonical order, whatever order it was given in', () => {
    const one = { list: [{ x: [3, 1] }, 'b', [2], null, 'a'] }
    const other = { list: ['a', null, [2], 'b', { x: [1, 3] }] }
    const [x] = rankUnordered([one])
    const [y] = rankUnordered([{ padding: [7, 8, 9] }, other]).slice(1)
    expect(JSON.stringify(x?.value)).toBe(JSON.stringify(y?.value))
  })

  it('ranks shared subtrees once', () => {
    const shared = { a: [1, 2] }
    expect(same({ x: shared, y: [shared, shared] }, { x: { a: [2, 1] }, y: [{ a: [1, 2] }, shared] })).toBe(true)
  })

  it('ranks lists nested as deep as JSON.parse reads, in time about linear in their size', () => {
    const depth = 100_000
    let a: JsonValue = 0
    let b: JsonValue = 0
    for (let at = 0; at < depth; at++) {
      a = [a, at]
      b = [at, b]
    }
    expect(same(a, b)).toBe(true)
  }, 60_000)
})
