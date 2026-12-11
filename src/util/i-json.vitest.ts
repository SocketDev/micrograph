import { describe, expect, it } from 'vitest'

import { iJsonBreak } from './i-json.js'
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

  it('reads values nested far past the call stack', async () => {
    const deep: unknown = JSON.parse(`${'['.repeat(200_000)}"\\ud800"${']'.repeat(200_000)}`)
    expect(await iJsonBreak(deep)).toBe('has a lone surrogate')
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
