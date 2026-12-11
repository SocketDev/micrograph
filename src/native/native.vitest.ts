import { describe, expect, it } from 'vitest'

import { GRAPH_QUERY_NATIVE_VERSION } from '../query/graph-query-native.js'
import { native, useNative } from './native.js'

describe('native', () => {
  it('loads one build and keeps it', () => {
    expect(native().version()).toBe(GRAPH_QUERY_NATIVE_VERSION)
    expect(native()).toBe(native())
  })

  it('refuses another path once loaded', () => {
    native()
    expect(() => useNative('/elsewhere.node')).toThrow(/already loaded/)
  })
})
