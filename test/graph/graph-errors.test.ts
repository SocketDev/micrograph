import { describe, expect, it } from 'vitest'

import { loadGraphQueryNative } from '../../src/engine/engine-load.js'
import { GraphRecordError, GraphTextError, engineError } from '../../src/graph/graph-errors.js'
import { GraphSpecError } from '../../src/graph/graph-spec.js'
import { NATIVE } from '../helpers/test-query.js'

const refuse = (rule: string, message: string) => new GraphRecordError(rule, message)

function thrownBy(call: () => unknown): unknown {
  try {
    call()
  } catch (error) {
    return error
  }
  throw new Error('nothing was thrown')
}

describe('engine errors', () => {
  it('reads an engine refusal by its kind', () => {
    expect(engineError(thrownBy(() => new NATIVE.NativeSpec('{')), refuse)).toBeInstanceOf(GraphSpecError)
    const engineThrown = (message: string) => Object.assign(new Error(message), { code: 'GenericFailure' })
    expect(engineError(engineThrown('text:\nnot I-JSON'), refuse)).toEqual(new GraphTextError('not I-JSON'))
    expect(engineError(engineThrown('record:W3\nno member'), refuse)).toEqual(new GraphRecordError('W3', 'no member'))
  })

  it('keeps an error the engine did not throw', () => {
    const missing = thrownBy(() => loadGraphQueryNative('/no/such/micrograph-native.node'))
    expect(missing).toMatchObject({ code: 'MODULE_NOT_FOUND' })
    expect(engineError(missing, refuse)).toBe(missing)
    const host = new Error('record:W1\nfrom the host')
    expect(engineError(host, refuse)).toBe(host)
  })
})
