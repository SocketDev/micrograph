import { describe, expect, it } from 'vitest'

import { CYCLONEDX_FULL } from '../testing/test-cyclonedx.js'
import { cycloneDXDifference } from './cyclonedx-equivalence.js'
import { cycloneDXJson, parseCycloneDX } from './cyclonedx-bom.js'

import type { CycloneDXJsonObject, CycloneDXRule } from './cyclonedx-bom.js'
import type { JsonValue } from '../util/canonical-json.js'

const APP = { type: 'application', 'bom-ref': 'app', name: 'app' }
const ONE = { type: 'library', 'bom-ref': 'one', name: 'one' }

function bom(members: CycloneDXJsonObject): CycloneDXJsonObject {
  return {
    bomFormat: 'CycloneDX',
    specVersion: '1.6',
    metadata: { component: APP },
    components: [ONE],
    dependencies: [{ ref: 'app', dependsOn: ['one'] }],
    services: [{ 'bom-ref': 'svc', name: 'svc' }],
    ...members,
  }
}

const REFUSED: readonly (readonly [CycloneDXRule, JsonValue])[] = [
  ['notCycloneDX', []],
  ['notCycloneDX', bom({ bomFormat: 'SPDX' })],
  ['specVersion', bom({ specVersion: '1.4' })],
  ['specVersion', bom({ specVersion: 1.6 })],
  ['noRootComponent', { bomFormat: 'CycloneDX', specVersion: '1.6' }],
  ['noRootComponent', bom({ metadata: { tools: [] } })],
  ['malformed', bom({ metadata: [] })],
  ['malformed', bom({ components: {} })],
  ['malformed', bom({ components: [ONE, 'two'] })],
  ['malformed', bom({ components: [{ ...ONE, name: 1 }] })],
  ['malformed', bom({ components: [{ ...ONE, scope: 'needed' }] })],
  ['malformed', bom({ components: [{ ...ONE, tags: [1] }] })],
  ['malformed', bom({ components: [{ ...ONE, 'bom-ref': '' }] })],
  ['malformed', bom({ dependencies: [{ ref: 'app', dependsOn: ['one', 'one'] }] })],
  ['malformed', bom({ dependencies: [{ ref: 'app', provides: 'one' }] })],
  ['malformed', bom({ dependencies: [{ ref: 7 }] })],
  ['malformed', bom({ services: [{ 'bom-ref': 7, name: 'svc' }] })],
  ['unknownMember', bom({ components: [{ ...ONE, licence: 'MIT' }] })],
  ['unknownMember', bom({ dependencies: [{ ref: 'app', dependsOnNothing: true }] })],
  ['noBomRef', bom({ components: [{ type: 'library', name: 'one' }] })],
  ['noBomRef', bom({ metadata: { component: { type: 'application', name: 'app' } } })],
  ['noBomRef', bom({ components: [{ ...ONE, components: [{ type: 'file', name: 'f' }] }] })],
  ['duplicateBomRef', bom({ components: [ONE, ONE] })],
  ['duplicateBomRef', bom({ components: [ONE, { ...APP, type: 'library' }] })],
  ['duplicateBomRef', bom({ services: [{ 'bom-ref': 'one', name: 'svc' }] })],
  ['duplicateBomRef', bom({ components: [{ ...ONE, components: [ONE] }] })],
  ['unknownRef', bom({ dependencies: [{ ref: 'app', dependsOn: ['nothing'] }] })],
  ['unknownRef', bom({ dependencies: [{ ref: 'nothing' }] })],
  ['serviceDependency', bom({ dependencies: [{ ref: 'svc', dependsOn: ['one'] }] })],
  ['serviceDependency', bom({ dependencies: [{ ref: 'app', dependsOn: ['svc'] }] })],
  [
    'serviceDependency',
    bom({
      services: [{ name: 'outer', services: [{ 'bom-ref': 'inner', name: 'inner' }] }],
      dependencies: [{ ref: 'app', dependsOn: ['inner'] }],
    }),
  ],
  ['duplicateDependency', bom({ dependencies: [{ ref: 'one' }, { ref: 'one', dependsOn: [] }] })],
  ['signedOrder', bom({ signature: { algorithm: 'ES256', value: 'c2ln' } })],
  [
    'signedOrder',
    bom({ components: [{ ...ONE, signature: { algorithm: 'ES256', value: 'c2ln' }, components: [APP] }] }),
  ],
]

describe('parseCycloneDX', () => {
  it('refuses each construct the core cannot hold, by its rule', () => {
    for (const [rule, json] of REFUSED) {
      let caught: unknown
      try {
        parseCycloneDX(json)
      } catch (error) {
        caught = error
      }
      expect([JSON.stringify(json), caught]).toEqual([
        JSON.stringify(json),
        expect.objectContaining({ rule }),
      ])
    }
  })

  it('takes a signed component that lists no components, and services outside the graph', () => {
    const signed = bom({
      components: [{ ...ONE, signature: { algorithm: 'ES256', value: 'c2ln' }, components: [] }],
    })
    expect(parseCycloneDX(signed).components.map(({ bomRef }) => bomRef)).toEqual(['app', 'one'])
    expect(cycloneDXDifference(signed, cycloneDXJson(parseCycloneDX(signed)))).toBeUndefined()
  })

  it('keeps a member named __proto__ as a member', () => {
    const json: unknown = JSON.parse(
      '{"bomFormat":"CycloneDX","specVersion":"1.6","__proto__":{"polluted":true},' +
        '"metadata":{"component":{"type":"application","bom-ref":"app","name":"app"}}}',
    )
    const written = cycloneDXJson(parseCycloneDX(json))
    expect(Object.hasOwn(written, '__proto__')).toBe(true)
    expect(Object.getPrototypeOf(written)).toBe(Object.prototype)
    expect(cycloneDXDifference(json, written)).toBeUndefined()
    const component: unknown = JSON.parse(
      '{"bomFormat":"CycloneDX","specVersion":"1.6","metadata":{"component":' +
        '{"type":"application","bom-ref":"app","name":"app","__proto__":{}}}}',
    )
    expect(() => parseCycloneDX(component)).toThrow(expect.objectContaining({ rule: 'unknownMember' }))
  })

  it('reads metadata.component first, then the components in document order', () => {
    expect(parseCycloneDX(CYCLONEDX_FULL).components.map(({ bomRef, parent }) => [bomRef, parent])).toEqual([
      ['app', undefined],
      ['app-module', 'app'],
      ['pkg:npm/alpha@1.0.0', undefined],
      ['pkg:npm/beta@2.0.0', undefined],
      ['pkg:npm/gamma@3.0.0', 'pkg:npm/beta@2.0.0'],
      ['delta.txt', 'pkg:npm/gamma@3.0.0'],
      ['pkg:npm/epsilon@1.0.0', undefined],
      ['pkg:npm/zeta@1.0.0', undefined],
      ['eta', undefined],
      ['theta', undefined],
      ['iota', undefined],
      ['kappa', undefined],
    ])
  })
})
