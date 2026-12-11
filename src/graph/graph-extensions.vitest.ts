import { describe, expect, it } from 'vitest'

import specJson from '../format/micro-sbom-spec.json' with { type: 'json' }
import { bindGraphExtensions } from './graph-extensions.js'
import { GraphSpecError, compileGraphSpec } from './graph-spec.js'
import { LOCKFILE_FORM } from '../lockfile/lockfile-form.js'

function withParams(params: Record<string, unknown>): unknown {
  const [lockfile] = specJson.extensions
  return {
    ...specJson,
    extensions: [{ ...lockfile, params: { ...lockfile?.params, ...params } }],
  }
}

describe('spec extensions', () => {
  it('refuses a spec that names an extension no host registered', () => {
    const spec = compileGraphSpec(specJson)
    expect(() => bindGraphExtensions(spec, [])).toThrow(
      new GraphSpecError('Spec extension lockfileForm has no registered check'),
    )
  })

  it('binds the lockfile form to the walks and slots the spec names', () => {
    const spec = compileGraphSpec(specJson)
    const [bound] = bindGraphExtensions(spec, [LOCKFILE_FORM])
    expect(bound?.rule).toBe('W13')
  })

  it.each([
    [{ walk: 'nowhere' }, 'names no walk for walk'],
    [{ groups: 'package' }, 'walks from no group its members list'],
    [{ via: 'origin' }, 'names no slot origin'],
    [{ unreached: 'group' }, 'reads its unreached otherwise than its groups'],
    [{ flags: ['unresolved', 'dev'] }, 'names no flag dev'],
    [{ labels: ['package', 'nothing'] }, 'names no kind nothing'],
  ])('refuses parameters that do not fit the spec: %o', (params, detail) => {
    const spec = compileGraphSpec(withParams(params))
    expect(() => bindGraphExtensions(spec, [LOCKFILE_FORM])).toThrow(
      new GraphSpecError(`Spec extension lockfileForm: ${detail}`),
    )
  })
})
