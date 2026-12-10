import { describe, expect, it } from 'vitest'

import atlasJson from '../testing/test-atlas-spec.json' with { type: 'json' }
import { GraphSpecError, compileGraphSpec } from './graph-spec.js'

describe('a spec', () => {
  it('names builder inputs by its own member', () => {
    expect(compileGraphSpec(atlasJson).inputTypeMember).toBe('of')
  })

  it('refuses a type member a kind also has', () => {
    for (const name of ['typeMember', 'inputTypeMember']) {
      for (const [member, kind] of [
        ['label', 'route'],
        ['next', 'stop'],
        ['unmapped', 'stop'],
      ]) {
        expect(() => compileGraphSpec({ ...atlasJson, [name]: member })).toThrow(
          new GraphSpecError(`Spec ${name}: is a member of ${kind}`),
        )
      }
    }
  })
})
