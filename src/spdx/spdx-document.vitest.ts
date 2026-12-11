import { describe, expect, it } from 'vitest'

import { SPDX_FULL, SPDX_ROOT_ONLY } from '../testing/test-spdx.js'
import { SPDXError, parseSPDX, spdxJson, spdxStatesOnlyTheGraph } from './spdx-document.js'
import { spdxDifference } from './spdx-equivalence.js'

import type { SPDXJsonObject, SPDXRule } from './spdx-document.js'

const BASE = SPDX_ROOT_ONLY
const ONE = { SPDXID: 'SPDXRef-one', name: 'one', downloadLocation: 'NOASSERTION' }

function withRelationships(...relationships: SPDXJsonObject[]): SPDXJsonObject {
  return {
    ...BASE,
    packages: [
      { SPDXID: 'SPDXRef-one', name: 'one', downloadLocation: 'NOASSERTION' },
      { SPDXID: 'SPDXRef-two', name: 'two', downloadLocation: 'NOASSERTION' },
    ],
    files: [{ SPDXID: 'SPDXRef-file', fileName: './f', checksums: [] }],
    relationships: [
      { spdxElementId: 'SPDXRef-DOCUMENT', relationshipType: 'DESCRIBES', relatedSpdxElement: 'SPDXRef-one' },
      ...relationships,
    ],
  }
}

function dependsOn(a: string, b: string): SPDXJsonObject {
  return { spdxElementId: a, relationshipType: 'DEPENDS_ON', relatedSpdxElement: b }
}

const REFUSED: readonly (readonly [SPDXRule, unknown])[] = [
  ['notSPDX', { bomFormat: 'CycloneDX' }],
  ['notSPDX', [1]],
  ['spdxVersion', { ...BASE, spdxVersion: 'SPDX-2.2' }],
  ['malformed', { ...BASE, name: Number.NaN }],
  ['malformed', { ...BASE, SPDXID: 'SPDXRef-other' }],
  ['malformed', { ...BASE, documentNamespace: 'https://example.com/a#b' }],
  ['malformed', { ...BASE, packages: {} }],
  ['malformed', withRelationships({ spdxElementId: 'SPDXRef-one', relationshipType: 'USES', relatedSpdxElement: 'SPDXRef-two' })],
  ['unknownMember', { ...BASE, extra: true }],
  ['unknownMember', { ...BASE, packages: [{ SPDXID: 'SPDXRef-one', name: 'one', downloadLocation: 'x', extra: 1 }] }],
  ['unknownMember', withRelationships({ ...dependsOn('SPDXRef-one', 'SPDXRef-two'), extra: 1 })],
  ['unknownMember', { ...BASE, extra: [] }],
  ['unknownMember', { ...BASE, packages: [{ SPDXID: 'SPDXRef-one', name: 'one', downloadLocation: 'x', extra: [] }] }],
  ['duplicateSpdxId', { ...withRelationships(), files: [{ SPDXID: 'SPDXRef-two', fileName: './f', checksums: [] }] }],
  ['noDescribedPackage', { ...BASE, relationships: [] }],
  [
    'severalDescribed',
    withRelationships({ spdxElementId: 'SPDXRef-two', relationshipType: 'DESCRIBED_BY', relatedSpdxElement: 'SPDXRef-DOCUMENT' }),
  ],
  [
    'describedNotPackage',
    withRelationships({ spdxElementId: 'SPDXRef-DOCUMENT', relationshipType: 'DESCRIBES', relatedSpdxElement: 'SPDXRef-file' }),
  ],
  ['severalDescribed', { ...withRelationships(), documentDescribes: ['SPDXRef-two'] }],
  ['describedNotPackage', { ...withRelationships(), documentDescribes: ['SPDXRef-file'] }],
  ['externalReference', withRelationships(dependsOn('SPDXRef-one', 'DocumentRef-other:SPDXRef-x'))],
  ['nonPackageDependency', withRelationships(dependsOn('SPDXRef-one', 'SPDXRef-file'))],
  ['nonPackageDependency', withRelationships(dependsOn('SPDXRef-one', 'SPDXRef-missing'))],
  [
    'nonPackageDependency',
    withRelationships({ spdxElementId: 'SPDXRef-DOCUMENT', relationshipType: 'DEV_DEPENDENCY_OF', relatedSpdxElement: 'SPDXRef-one' }),
  ],
  ['noneWithDependencies', withRelationships(dependsOn('SPDXRef-one', 'NONE'), dependsOn('SPDXRef-one', 'SPDXRef-two'))],
  ['noneWithDependencies', withRelationships(dependsOn('SPDXRef-one', 'NOASSERTION'), dependsOn('SPDXRef-one', 'NONE'))],
  [
    'malformed',
    withRelationships({ spdxElementId: 'NOASSERTION', relationshipType: 'DEPENDENCY_OF', relatedSpdxElement: 'SPDXRef-one' }),
  ],
  ['malformed', withRelationships(dependsOn('NONE', 'SPDXRef-one'))],
  ['malformed', { ...withRelationships(), packages: [{ SPDXID: 'NONE', name: 'none', downloadLocation: 'NOASSERTION' }] }],
  ['malformed', { ...withRelationships(), files: [{ SPDXID: 'SPDXRef-a/b', fileName: './f', checksums: [] }] }],
  ['malformed', { ...BASE, packages: [{ SPDXID: 'SPDXRef-one', name: 1, downloadLocation: 'NOASSERTION' }] }],
  ['malformed', { ...BASE, packages: [{ SPDXID: 'SPDXRef-one', downloadLocation: 'NOASSERTION' }] }],
  ['malformed', { ...BASE, packages: [{ SPDXID: 'SPDXRef-one', name: 'one' }] }],
  ['malformed', { ...BASE, packages: [{ ...ONE, filesAnalyzed: 'false' }] }],
  ['malformed', { ...BASE, packages: [{ ...ONE, primaryPackagePurpose: 'LIB' }] }],
  ['malformed', { ...BASE, packages: [{ ...ONE, attributionTexts: [1] }] }],
]

describe('parseSPDX', () => {
  it.each(REFUSED.map(([rule, json], at) => [at, rule, json] as const))('refuses case %i: %s', (_, rule, json) => {
    expect(() => parseSPDX(json)).toThrow(expect.objectContaining({ name: 'SPDXError', rule }))
  })

  it('reads each relationship that states a dependency as an edge of the dependent', () => {
    const doc = parseSPDX(SPDX_FULL)
    const of = (name: string) => doc.dependencies.get(`SPDXRef-${name}`)
    expect(doc.root).toBe('SPDXRef-app')
    expect([...(of('app')?.dependsOn ?? [])].sort()).toEqual(['SPDXRef-alpha', 'SPDXRef-beta', 'SPDXRef-iota'])
    expect(of('beta')?.unresolved).toBe(false)
    expect([...(of('beta')?.dependsOn ?? [])].sort()).toEqual(['SPDXRef-alpha', 'SPDXRef-gamma'])
    expect(of('beta')?.statements).toHaveLength(3)
    expect(of('gamma')?.dependsOn).toEqual(['SPDXRef-delta'])
    expect(of('gamma')?.statements).toHaveLength(2)
    expect(of('eps')).toMatchObject({ dependsOn: [], unresolved: true })
    expect(of('zeta')).toMatchObject({ dependsOn: [], unresolved: false })
    expect(of('kappa')).toMatchObject({ dependsOn: [], unresolved: false, statements: [] })
    expect(doc.relationships.map(({ relationshipType }) => relationshipType).sort()).toEqual([
      'CONTAINS',
      'DEPENDENCY_OF',
      'DESCRIBES',
      'GENERATED_FROM',
      'HAS_PREREQUISITE',
      'OTHER',
      'STATIC_LINK',
    ])
  })

  it('reads NOASSERTION beside stated dependencies as more that may exist', () => {
    const doc = parseSPDX(
      withRelationships(dependsOn('SPDXRef-two', 'NOASSERTION'), {
        spdxElementId: 'SPDXRef-one',
        relationshipType: 'DEPENDENCY_OF',
        relatedSpdxElement: 'SPDXRef-two',
      }),
    )
    expect(doc.dependencies.get('SPDXRef-two')).toMatchObject({ dependsOn: ['SPDXRef-one'], unresolved: true })
  })

  it('tells the statements the graph alone states from those it does not', () => {
    const doc = parseSPDX(SPDX_FULL)
    const only = [...doc.dependencies]
      .filter(([spdxId, dependencies]) => spdxStatesOnlyTheGraph(spdxId, dependencies))
      .map(([spdxId]) => spdxId)
      .sort()
    expect(only).toEqual(['SPDXRef-alpha', 'SPDXRef-eps', 'SPDXRef-iota', 'SPDXRef-kappa', 'SPDXRef-theta'])
    const plain = { dependsOn: ['SPDXRef-two'], unresolved: false }
    expect(spdxStatesOnlyTheGraph('SPDXRef-one', { ...plain, statements: [dependsOn('SPDXRef-one', 'SPDXRef-two')] })).toBe(true)
    expect(
      spdxStatesOnlyTheGraph('SPDXRef-one', {
        ...plain,
        statements: [{ ...dependsOn('SPDXRef-one', 'SPDXRef-two'), comment: 'Why.' }],
      }),
    ).toBe(false)
    expect(
      spdxStatesOnlyTheGraph('SPDXRef-one', {
        ...plain,
        statements: [dependsOn('SPDXRef-one', 'SPDXRef-two'), dependsOn('SPDXRef-one', 'SPDXRef-two')],
      }),
    ).toBe(false)
    expect(spdxStatesOnlyTheGraph('SPDXRef-one', { dependsOn: [], unresolved: false, statements: [dependsOn('SPDXRef-one', 'NONE')] })).toBe(false)
  })

  it('takes the described package from documentDescribes alone', () => {
    const { relationships, ...json } = withRelationships()
    expect(relationships).toHaveLength(1)
    expect(parseSPDX({ ...json, documentDescribes: ['SPDXRef-two'] }).root).toBe('SPDXRef-two')
  })

  it('keeps a dependency whose dependent is no package as a relationship', () => {
    const doc = parseSPDX(withRelationships(dependsOn('SPDXRef-file', 'SPDXRef-two')))
    expect(doc.relationships).toContainEqual(dependsOn('SPDXRef-file', 'SPDXRef-two'))
    expect(doc.dependencies.get('SPDXRef-file')).toBeUndefined()
  })

  it('writes the document it read', () => {
    expect(spdxDifference(SPDX_FULL, spdxJson(parseSPDX(SPDX_FULL)))).toBeUndefined()
  })

  it('reads values nested as deep as JSON.parse reads, in time linear in their depth', () => {
    const depth = 100_000
    let nested: SPDXJsonObject = { leaf: true }
    for (let at = 0; at < depth; at++) {
      nested = { at: [nested] }
    }
    const json = { ...BASE, comment: nested }
    expect(spdxDifference(json, spdxJson(parseSPDX(json)))).toBeUndefined()
  }, 60_000)
})
