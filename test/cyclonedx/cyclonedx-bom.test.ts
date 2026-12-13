import { describe, expect, it } from 'vitest'

import { CYCLONEDX_FULL } from '../helpers/test-cyclonedx.js'
import { cycloneDXDifference } from '../../src/cyclonedx/cyclonedx-equivalence.js'
import { CycloneDXError, cycloneDXJson, parseCycloneDX } from '../../src/cyclonedx/cyclonedx-bom.js'
import { GRAPH_MAX_DEPTH } from '../../src/util/i-json.js'
import { GRAPH_MAX_VALUE_DEPTH } from '../../src/overlay/overlay-records.js'

import type { CycloneDXJsonObject, CycloneDXRule } from '../../src/cyclonedx/cyclonedx-bom.js'
import type { JsonValue } from '../../src/util/canonical-json.js'

const APP = { type: 'application', 'bom-ref': 'app', name: 'app' }
const ONE = { type: 'library', 'bom-ref': 'one', name: 'one' }
const SIGNATURE = { algorithm: 'ES256', value: 'c2ln' }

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
  ['malformed', bom({ metadata: [] })],
  ['malformed', bom({ components: {} })],
  ['malformed', bom({ components: [ONE, 'two'] })],
  ['malformed', bom({ components: [{ ...ONE, name: 1 }] })],
  ['malformed', bom({ components: [{ ...ONE, scope: 'needed' }] })],
  ['malformed', bom({ components: [{ ...ONE, tags: [1] }] })],
  ['malformed', bom({ components: [{ ...ONE, 'bom-ref': '' }] })],
  ['malformed', bom({ components: [{ ...ONE, hashes: [{ alg: 'SHA-999', content: '00' }] }] })],
  ['malformed', bom({ components: [{ ...ONE, externalReferences: [{ type: 'vcs' }] }] })],
  ['malformed', bom({ components: [{ ...ONE, externalReferences: [{ type: 'homepage', url: 'https://one.example' }] }] })],
  ['malformed', bom({ components: [{ ...ONE, supplier: { name: 'S', email: 's@example.com' } }] })],
  ['malformed', bom({ components: [{ ...ONE, authors: ['Author'] }] })],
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
  ['signedOrder', bom({ signature: { algorithm: 'ES256', value: 'c2ln' } })],
  [
    'signedOrder',
    bom({ components: [{ ...ONE, signature: SIGNATURE, components: [{ type: 'file', 'bom-ref': 'f', name: 'f' }] }] }),
  ],
  ['signedOrder', bom({ components: [{ ...ONE, signature: SIGNATURE, components: [] }] })],
  [
    'duplicateBomRef',
    bom({ metadata: { component: APP, tools: { components: [{ ...ONE, name: 'tool' }] } } }),
  ],
  ['duplicateBomRef', bom({ vulnerabilities: [{ 'bom-ref': 'one', id: 'EXAMPLE-1' }] })],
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

  it('refuses a BOM holding a value JSON cannot as malformed', () => {
    expect(() => parseCycloneDX({ ...bom({}), version: Number.NaN })).toThrow(
      expect.objectContaining({ rule: 'malformed' }),
    )
  })

  it('keeps a bom-ref repeated by objects outside the inventory and its services', () => {
    const tool = { type: 'application', 'bom-ref': 'tool', name: 'tool' }
    const json = bom({
      metadata: { component: APP, tools: { components: [tool] } },
      annotations: [{ annotator: { component: tool }, subjects: ['one'], text: 'note' }],
    })
    expect(cycloneDXDifference(json, cycloneDXJson(parseCycloneDX(json)))).toBeUndefined()
    expect(() => parseCycloneDX({ ...json, dependencies: [{ ref: 'tool' }] })).toThrow(
      expect.objectContaining({ rule: 'unknownRef' }),
    )
  })

  it('takes a signed component with no components member, and services outside the graph', () => {
    const signed = bom({ components: [{ ...ONE, signature: SIGNATURE }] })
    expect(parseCycloneDX(signed).components.map(({ bomRef }) => bomRef)).toEqual(['app', 'one'])
    expect(cycloneDXDifference(signed, cycloneDXJson(parseCycloneDX(signed)))).toBeUndefined()
  })

  it('reads a BOM with no metadata.component, entries of services and several entries of one component', () => {
    for (const json of [
      { bomFormat: 'CycloneDX', specVersion: '1.6' },
      bom({ metadata: { tools: [] }, dependencies: [{ ref: 'one' }] }),
      bom({
        services: [{ name: 'outer', services: [{ 'bom-ref': 'inner', name: 'inner' }] }, { 'bom-ref': 'svc', name: 'svc' }],
        dependencies: [
          { ref: 'svc', dependsOn: ['one', 'inner'] },
          { ref: 'inner' },
          { ref: 'app', dependsOn: ['inner', 'one'] },
          { ref: 'one' },
          { ref: 'one', dependsOn: [] },
          { ref: 'one', dependsOn: ['app'], provides: ['svc'] },
        ],
      }),
    ]) {
      expect(cycloneDXDifference(json, cycloneDXJson(parseCycloneDX(json)))).toBeUndefined()
    }
    const read = parseCycloneDX(bom({ dependencies: [{ ref: 'svc', dependsOn: ['one'] }, { ref: 'one' }, { ref: 'one', dependsOn: ['svc'] }] }))
    expect(read.rest['dependencies']).toEqual([{ ref: 'svc', dependsOn: ['one'] }])
    expect(read.dependencies.get('one')).toEqual([{ dependsOn: [] }, { dependsOn: ['svc'] }])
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

  // Each level of components nests two deeper, below the BOM at depth 1.
  function nestedComponents(levels: number): CycloneDXJsonObject {
    let nested: CycloneDXJsonObject = { type: 'file', 'bom-ref': `c${levels}`, name: 'leaf' }
    for (let at = levels - 1; at > 0; at--) {
      nested = { type: 'file', 'bom-ref': `c${at}`, name: 'part', components: [nested] }
    }
    return bom({ components: [nested], dependencies: [] })
  }

  it('reads components nested as deep as a document may', () => {
    const levels = Math.floor((GRAPH_MAX_DEPTH - 1) / 2)
    const deep = nestedComponents(levels)
    const parsed = parseCycloneDX(deep)
    expect(parsed.components).toHaveLength(levels + 1)
    expect(cycloneDXDifference(deep, cycloneDXJson(parsed))).toBeUndefined()
    expect(() => parseCycloneDX(nestedComponents(levels + 1))).toThrow(
      new CycloneDXError('malformed', `The BOM nests deeper than ${GRAPH_MAX_DEPTH}`),
    )
    const leaf = `c${levels}`
    const deeper = {
      ...parsed,
      components: parsed.components.map(component =>
        component.bomRef === leaf
          ? { ...component, members: new Map([...component.members, ['name', { a: {} }] as const]) }
          : component,
      ),
    }
    expect(() => cycloneDXJson(deeper)).toThrow(
      new CycloneDXError('unwritable', `The BOM would nest deeper than ${GRAPH_MAX_DEPTH}`),
    )
  })

  it('refuses a member nesting deeper than an overlay value may', () => {
    const pedigree = (depth: number) => {
      let value: JsonValue = {}
      for (let level = 1; level < depth; level++) {
        value = { notes: value }
      }
      return value
    }
    const withPedigree = (depth: number) =>
      bom({ components: [{ type: 'library', 'bom-ref': 'c', name: 'c', pedigree: pedigree(depth) }], dependencies: [] })
    expect(parseCycloneDX(withPedigree(GRAPH_MAX_VALUE_DEPTH)).components).toHaveLength(2)
    expect(() => parseCycloneDX(withPedigree(GRAPH_MAX_VALUE_DEPTH + 1))).toThrow(
      new CycloneDXError('malformed', `The pedigree of c nests deeper than ${GRAPH_MAX_VALUE_DEPTH}`),
    )
  })
})
