import { describe, expect, it } from 'vitest'

import specJson from '../format/micro-sbom-spec.json' with { type: 'json' }
import { bindGraphExtensions } from './graph-extensions.js'
import { GraphSpecError, compileGraphSpec } from './graph-spec.js'

describe('spec extensions', () => {
  it('refuses a spec that names an extension no host registered', () => {
    const spec = compileGraphSpec(specJson)
    expect(() => bindGraphExtensions(spec, [])).toThrow(
      new GraphSpecError('Spec extension lockfileForm has no registered check'),
    )
  })
})
