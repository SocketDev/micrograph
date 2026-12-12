import { runInNewContext } from 'node:vm'

import { describe, expect, it } from 'vitest'

import { GRAPH_MAX_DEPTH, iJsonBreak } from './i-json.js'
import { setYieldHook } from './yield.js'

const bare = { a: [1] }
Object.setPrototypeOf(bare, null)
const hidden = { a: 1 }
Object.defineProperty(hidden, 'toJSON', { value: () => 1 })
const bareHidden = { a: 1 }
Object.setPrototypeOf(bareHidden, null)
Object.defineProperty(bareHidden, 'toJSON', { value: () => 1 })
const listed = [1]
Object.defineProperty(listed, 'toJSON', { value: () => [2] })

describe('iJsonBreak', () => {
  it.each([
    ['a pair', ['a😀b'], undefined],
    ['the largest number', [-Number.MAX_VALUE], undefined],
    ['a high surrogate alone', ['a\ud800'], 'has a lone surrogate'],
    ['a low surrogate alone', ['\udc00a'], 'has a lone surrogate'],
    ['a reversed pair', ['\ude00\ud83d'], 'has a lone surrogate'],
    ['a noncharacter', [{ a: '\ufdd0' }], 'has noncharacter U+FDD0'],
    ['an astral noncharacter', ['\u{10ffff}'], 'has noncharacter U+10FFFF'],
    ['a noncharacter in a name', { '\ufffe': 1 }, 'has noncharacter U+FFFE'],
    ['an infinite number', [{ n: -Infinity }], "has a number beyond binary64's range"],
    ['two breaks', [{ n: Infinity, a: '\ud800' }], "has a number beyond binary64's range"],
    ['an object with no prototype', bare, undefined],
    ['undefined', undefined, 'has a value JSON cannot hold'],
    ['a symbol', [Symbol('s')], 'has a value JSON cannot hold'],
    ['NaN', { n: NaN }, 'has a value JSON cannot hold'],
    ['a hole', [1, , 2], 'has a value JSON cannot hold'],
    ['a class instance', [new (class {})()], 'has a value JSON cannot hold'],
    ['a boxed string', [new String('a')], 'has a value JSON cannot hold'],
    ['an object of another realm', runInNewContext('({ a: [1] })'), undefined],
    ['a member named toJSON', { toJSON: 'a' }, undefined],
    ['a hidden toJSON', hidden, 'has a value JSON cannot hold'],
    ['a hidden toJSON with no prototype', bareHidden, 'has a value JSON cannot hold'],
    ['an array with toJSON', listed, 'has a value JSON cannot hold'],
    ['a sparse array past a break', ['\ud800', ...Array<number>(1)], 'has a lone surrogate'],
    ['a vast sparse array', Array<number>(2 ** 32 - 1), 'has a value JSON cannot hold'],
  ])('reads %s', async (_, value, expected) => {
    expect(await iJsonBreak(value)).toBe(expected)
  })

  it('reads values as deep as the limit and refuses deeper ones', async () => {
    const nested = (depth: number, inner: string): unknown =>
      JSON.parse(`${'['.repeat(depth)}${inner}${']'.repeat(depth)}`)
    expect(await iJsonBreak(nested(GRAPH_MAX_DEPTH, '1'))).toBeUndefined()
    expect(await iJsonBreak(nested(GRAPH_MAX_DEPTH, '{}'))).toBe(
      `nests deeper than ${GRAPH_MAX_DEPTH}`,
    )
    expect(await iJsonBreak([nested(GRAPH_MAX_DEPTH, '1'), '\ud800'])).toBe(
      `nests deeper than ${GRAPH_MAX_DEPTH}`,
    )
    expect(await iJsonBreak(nested(200_000, '1'))).toBe(
      `nests deeper than ${GRAPH_MAX_DEPTH}`,
    )
  })

  it('ends on a value that holds itself', async () => {
    const cycle: unknown[] = []
    cycle.push(cycle)
    expect(await iJsonBreak(cycle)).toBe(`nests deeper than ${GRAPH_MAX_DEPTH}`)
  })

  it('yields to its host during a long walk', async () => {
    let yields = 0
    setYieldHook({ shouldYield: () => true, yield: async () => void yields++ })
    try {
      expect(await iJsonBreak(Array.from({ length: 10_000 }, () => 'a'))).toBeUndefined()
    } finally {
      setYieldHook({ shouldYield: () => false, yield: () => Promise.resolve() })
    }
    expect(yields).toBe(2)
  })
})
