import { describe, expect, it } from 'vitest'

import { CYCLONEDX_DOCUMENTS, CYCLONEDX_FULL, reorderedCycloneDX } from '../helpers/test-cyclonedx.js'
import { cycloneDXDifference } from '../../src/cyclonedx/cyclonedx-equivalence.js'

import type { CycloneDXJsonObject } from '../../src/cyclonedx/cyclonedx-bom.js'

const APP: CycloneDXJsonObject = {
  'bom-ref': 'app',
  name: 'app',
  components: [{ 'bom-ref': 'm', name: 'm', hashes: [{ alg: 'MD5', content: '1' }] }],
}

const BASE: CycloneDXJsonObject = {
  bomFormat: 'CycloneDX',
  specVersion: '1.6',
  metadata: { component: APP },
  components: [
    { 'bom-ref': 'a', name: 'a', components: [{ 'bom-ref': 'n', name: 'n' }] },
    { 'bom-ref': 'b', name: 'b' },
  ],
  services: [{ name: 'one' }, { name: 'two' }],
  dependencies: [
    { ref: 'app', dependsOn: ['a', 'b'] },
    { ref: 'a', dependsOn: ['b'], provides: ['b', 'n'] },
    { ref: 'b' },
  ],
}

describe('cycloneDXDifference', () => {
  it('leaves out the order of the inventory and its graph, and their empty lists', () => {
    for (const [, json] of CYCLONEDX_DOCUMENTS) {
      expect(cycloneDXDifference(json, reorderedCycloneDX(json))).toBeUndefined()
    }
    expect(cycloneDXDifference(BASE, reorderedCycloneDX(BASE))).toBeUndefined()
    expect(
      cycloneDXDifference(
        { ...BASE, dependencies: [{ ref: 'b', dependsOn: [] }, { ref: 'a', dependsOn: ['b'], provides: ['b', 'n'] }, { ref: 'app', dependsOn: ['b', 'a'] }] },
        BASE,
      ),
    ).toBeUndefined()
  })

  it('names where a BOM differs otherwise', () => {
    const cases: [CycloneDXJsonObject, string][] = [
      [{ ...BASE, specVersion: '1.5' }, '/specVersion'],
      [{ ...BASE, serialNumber: 'urn:uuid:00000000-0000-4000-8000-000000000001' }, '/serialNumber'],
      [{ ...BASE, services: [{ name: 'two' }, { name: 'one' }] }, '/services/0/name'],
      [
        { ...BASE, dependencies: [{ ref: 'app', dependsOn: ['a', 'b'] }, { ref: 'a', dependsOn: ['b'], provides: ['n', 'b'] }, { ref: 'b' }] },
        '/dependencies/2/provides/0',
      ],
      [{ ...BASE, dependencies: [{ ref: 'app', dependsOn: ['a'] }, { ref: 'a', dependsOn: ['b'], provides: ['b', 'n'] }, { ref: 'b' }] }, '/dependencies/1/dependsOn'],
      [
        { ...BASE, components: [{ 'bom-ref': 'a', name: 'a' }, { 'bom-ref': 'b', name: 'b' }, { 'bom-ref': 'n', name: 'n' }] },
        '/components',
      ],
      [
        {
          ...BASE,
          metadata: {
            component: {
              'bom-ref': 'app',
              name: 'app',
              components: [{ 'bom-ref': 'm', name: 'm', hashes: [{ alg: 'MD5', content: '2' }] }],
            },
          },
        },
        '/metadata/component/components/0/hashes/0/content',
      ],
      [{ ...BASE, services: [] }, '/services'],
      [{ ...BASE, metadata: { component: APP, components: [] } }, '/metadata/components'],
      [{ ...BASE, dependencies: [{ ref: 'app', dependsOn: ['a', 'b'] }, { ref: 'a', dependsOn: ['b'], provides: [] }, { ref: 'b' }] }, '/dependencies/2/provides'],
      [{ ...BASE, 'a/b~c': true }, '/a~1b~0c'],
      [{ ...BASE, specVersion: '1.5', zz: true }, '/specVersion'],
      [{ ...BASE, aa: true, zz: true }, '/aa'],
    ]
    for (const [changed, at] of cases) {
      expect(cycloneDXDifference(BASE, changed)).toBe(at)
    }
  })

  it('keeps the order of every other list', () => {
    const json = JSON.parse(JSON.stringify(CYCLONEDX_FULL))
    json.components[0].hashes.reverse()
    expect(cycloneDXDifference(CYCLONEDX_FULL, json)).toMatch(/^\/components\/\d+\//)
  })

  it('refuses a BOM holding a value JSON cannot', () => {
    expect(() => cycloneDXDifference({ ...BASE, version: undefined }, BASE)).toThrow(TypeError)
  })
})
