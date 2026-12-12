import { describe, expect, it } from 'vitest'

import { GRAPH_QUERY_NATIVE_VERSION } from '../query/graph-query-native.js'
import { engine } from './engine.js'

describe('engine', () => {
  it('loads once', () => {
    expect(engine().version()).toBe(GRAPH_QUERY_NATIVE_VERSION)
    expect(engine()).toBe(engine())
  })
})
