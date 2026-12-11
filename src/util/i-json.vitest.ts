import { describe, expect, it } from 'vitest'

import { GRAPH_MAX_DEPTH, iJsonBreak } from './i-json.js'
import { setYieldHook } from './yield.js'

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
