import { isJsonObject } from '../../src/util/canonical-json.js'

import type { CycloneDXJsonObject } from '../../src/cyclonedx/cyclonedx-bom.js'
import type { JsonValue } from '../../src/util/canonical-json.js'

const SIGNATURE = {
  algorithm: 'ES256',
  value: 'c2lnbmF0dXJl',
}

/**
 * app → alpha, beta, app-module; alpha → beta, epsilon (no entry);
 * beta → alpha, gamma (nested in beta); gamma → delta (nested in gamma);
 * app-module (nested in app) → iota → app. Not reached from app: eta → theta,
 * kappa, and zeta (no entry).
 */
export const CYCLONEDX_FULL: CycloneDXJsonObject = {
  $schema: 'http://cyclonedx.org/schema/bom-1.6.schema.json',
  bomFormat: 'CycloneDX',
  specVersion: '1.6',
  serialNumber: 'urn:uuid:00000000-0000-4000-8000-000000000001',
  version: 2,
  metadata: {
    lifecycles: [{ phase: 'build' }],
    tools: {
      components: [
        { type: 'application', 'bom-ref': 'tool', name: 'example-generator', version: '1.0.0' },
      ],
    },
    component: {
      type: 'application',
      'bom-ref': 'app',
      name: 'example-app',
      version: '1.0.0',
      components: [{ type: 'library', 'bom-ref': 'app-module', name: 'example-module' }],
    },
    properties: [{ name: 'example:note', value: 'kept' }],
  },
  components: [
    {
      type: 'library',
      'mime-type': 'application/javascript',
      'bom-ref': 'pkg:npm/alpha@1.0.0',
      supplier: {
        'bom-ref': 'supplier',
        name: 'Example Supplier',
        address: { country: 'XX', locality: 'Example City', postalCode: '0000' },
        url: ['https://supplier.example'],
        contact: [{ 'bom-ref': 'supplier-contact', name: 'Example Contact', email: 'contact@supplier.example', phone: '000' }],
      },
      manufacturer: { name: 'Example Manufacturer' },
      authors: [{ name: 'Example Author', email: 'author@example.com' }, { name: 'Second Author' }],
      author: 'Example Author',
      publisher: 'Example Publisher',
      group: '',
      name: 'alpha',
      version: '1.0.0',
      description: 'A library',
      scope: 'required',
      hashes: [
        { alg: 'SHA-256', content: '0000000000000000000000000000000000000000000000000000000000000001' },
        { alg: 'SHA-1', content: '0000000000000000000000000000000000000001' },
      ],
      licenses: [{ license: { id: 'MIT' } }],
      copyright: 'Example Copyright',
      cpe: 'cpe:2.3:a:example:alpha:1.0.0:*:*:*:*:*:*:*',
      purl: 'pkg:npm/alpha@1.0.0',
      omniborId: ['gitoid:blob:sha1:0000000000000000000000000000000000000001'],
      swhid: ['swh:1:cnt:0000000000000000000000000000000000000001'],
      swid: { tagId: 'example-alpha', name: 'alpha' },
      modified: false,
      pedigree: { notes: 'Unchanged', ancestors: [{ type: 'library', name: 'alpha-origin' }] },
      externalReferences: [
        { type: 'vcs', url: 'https://vcs.example/alpha' },
        {
          type: 'distribution',
          url: 'https://registry.example/alpha-1.0.0.tgz',
          comment: 'as published',
          hashes: [{ alg: 'SHA-512', content: '0'.repeat(127) + '1' }],
        },
      ],
      evidence: { identity: [{ field: 'purl', confidence: 1 }] },
      releaseNotes: { type: 'patch', title: 'Fixes' },
      properties: [
        { name: 'example:twice', value: '1' },
        { name: 'example:twice', value: '2' },
      ],
      tags: ['second', 'first'],
      signature: SIGNATURE,
    },
    {
      type: 'framework',
      'bom-ref': 'pkg:npm/beta@2.0.0',
      name: 'beta',
      version: '2.0.0',
      scope: 'optional',
      components: [
        {
          type: 'library',
          'bom-ref': 'pkg:npm/gamma@3.0.0',
          name: 'gamma',
          version: '3.0.0',
          components: [{ type: 'file', 'bom-ref': 'delta.txt', name: 'delta.txt' }],
        },
      ],
    },
    { type: 'library', 'bom-ref': 'pkg:npm/epsilon@1.0.0', name: 'epsilon', scope: 'excluded' },
    {
      type: 'library',
      'bom-ref': 'pkg:npm/zeta@1.0.0',
      name: 'zeta',
      externalReferences: [
        'website',
        'vcs',
        'issue-tracker',
        'documentation',
        'mailing-list',
        'support',
        'chat',
        'social',
        'release-notes',
      ].map(type => ({ type, url: `https://zeta.example/${type}/${'page/'.repeat(24)}` })),
    },
    { type: 'application', 'bom-ref': 'eta', name: 'eta', purl: 'pkg:generic/eta@1', components: [] },
    { type: 'data', 'bom-ref': 'theta', name: 'theta', data: [{ type: 'dataset', name: 'rows' }] },
    {
      type: 'machine-learning-model',
      'bom-ref': 'iota',
      name: 'iota',
      modelCard: { modelParameters: { task: 'classification' } },
    },
    {
      type: 'cryptographic-asset',
      'bom-ref': 'kappa',
      name: 'kappa',
      cryptoProperties: { assetType: 'algorithm', algorithmProperties: { primitive: 'ae' } },
    },
  ],
  services: [
    {
      'bom-ref': 'svc',
      name: 'example-service',
      services: [{ 'bom-ref': 'svc-inner', name: 'example-inner-service' }],
    },
  ],
  externalReferences: [{ type: 'website', url: 'https://app.example' }],
  dependencies: [
    { ref: 'app', dependsOn: ['pkg:npm/beta@2.0.0', 'pkg:npm/alpha@1.0.0', 'app-module'] },
    { ref: 'pkg:npm/alpha@1.0.0', dependsOn: ['pkg:npm/epsilon@1.0.0', 'pkg:npm/beta@2.0.0'] },
    {
      ref: 'pkg:npm/beta@2.0.0',
      dependsOn: ['pkg:npm/alpha@1.0.0', 'pkg:npm/gamma@3.0.0'],
      provides: ['kappa', 'svc'],
    },
    { ref: 'pkg:npm/gamma@3.0.0', dependsOn: ['delta.txt'] },
    { ref: 'delta.txt' },
    { ref: 'app-module', dependsOn: ['iota'] },
    { ref: 'iota', dependsOn: ['app'] },
    { ref: 'eta', dependsOn: ['theta'] },
    { ref: 'theta', dependsOn: [] },
    { ref: 'kappa', provides: [] },
  ],
  compositions: [{ aggregate: 'incomplete', assemblies: ['app'], dependencies: ['app'] }],
  vulnerabilities: [
    { 'bom-ref': 'vulnerability', id: 'EXAMPLE-1', affects: [{ ref: 'pkg:npm/alpha@1.0.0' }] },
  ],
  annotations: [
    {
      subjects: ['pkg:npm/zeta@1.0.0'],
      annotator: { organization: { name: 'Example Annotator' } },
      timestamp: '2000-01-01T00:00:00Z',
      text: 'Unused',
    },
  ],
  properties: [{ name: 'example:bom', value: 'kept' }],
}

export const CYCLONEDX_1_5: CycloneDXJsonObject = {
  bomFormat: 'CycloneDX',
  specVersion: '1.5',
  version: 1,
  metadata: { component: { type: 'application', 'bom-ref': 'app', name: 'app' } },
  components: [
    {
      type: 'library',
      'bom-ref': 'one',
      name: 'one',
      supplier: { name: 'One Supplier', contact: [{ email: 'one@example.com' }] },
      hashes: [{ alg: 'MD5', content: '0'.repeat(31) + '1' }],
      externalReferences: [{ type: 'build-meta', url: 'https://one.example/build' }],
      properties: [{ value: 'unnamed' }],
    },
    { type: 'library', 'bom-ref': 'two', name: 'two' },
  ],
  dependencies: [
    { ref: 'app', dependsOn: ['one'] },
    { ref: 'one', dependsOn: ['two'] },
    { ref: 'two', dependsOn: [] },
  ],
}

export const CYCLONEDX_1_7: CycloneDXJsonObject = {
  bomFormat: 'CycloneDX',
  specVersion: '1.7',
  version: 1,
  metadata: { component: { type: 'application', 'bom-ref': 'app', name: 'app' } },
  components: [
    {
      type: 'library',
      'bom-ref': 'runtime',
      name: 'runtime',
      versionRange: 'vers:npm/>=1.0.0|<2.0.0',
      isExternal: true,
      patentAssertions: [{ assertionType: 'ownership', patentRefs: ['patent'] }],
      hashes: [{ alg: 'Streebog-256', content: '0'.repeat(63) + '1' }],
      externalReferences: [
        {
          type: 'patent',
          url: 'https://patents.example/1',
          properties: [{ name: 'example:office', value: 'XX' }, { name: 'example:granted' }],
        },
      ],
    },
  ],
  dependencies: [{ ref: 'app', dependsOn: ['runtime'] }],
  citations: [{ pointers: ['/components/0'], timestamp: '2000-01-01T00:00:00Z', attributedTo: 'app' }],
}

/** The root states no dependencies: it has no entry. */
export const CYCLONEDX_ROOT_UNSTATED: CycloneDXJsonObject = {
  bomFormat: 'CycloneDX',
  specVersion: '1.6',
  metadata: { component: { type: 'application', 'bom-ref': 'app', name: 'app' } },
  components: [{ type: 'library', 'bom-ref': 'one', name: 'one' }],
  dependencies: [{ ref: 'one', dependsOn: ['app'] }],
}

export const CYCLONEDX_ROOT_ONLY: CycloneDXJsonObject = {
  bomFormat: 'CycloneDX',
  specVersion: '1.6',
  metadata: { component: { type: 'application', 'bom-ref': 'app', name: 'app' } },
}

function library(ref: string): CycloneDXJsonObject {
  return { type: 'library', 'bom-ref': ref, name: ref }
}

/**
 * Compositions state the dependencies of app incomplete (app → complete,
 * first, unknown), of complete complete (no entry), of first and open
 * incomplete (first → empty; open has no entry), of unknown and empty unknown
 * (unknown → unstated; empty's entry lists none), and of unstated nothing.
 */
export const CYCLONEDX_COMPOSITIONS: CycloneDXJsonObject = {
  bomFormat: 'CycloneDX',
  specVersion: '1.6',
  metadata: { component: { type: 'application', 'bom-ref': 'app', name: 'app' } },
  components: ['complete', 'empty', 'first', 'open', 'unknown', 'unstated'].map(library),
  services: [{ 'bom-ref': 'service', name: 'service' }],
  dependencies: [
    { ref: 'app', dependsOn: ['complete', 'first', 'unknown'] },
    { ref: 'empty' },
    { ref: 'first', dependsOn: ['empty'] },
    { ref: 'unknown', dependsOn: ['unstated'] },
  ],
  compositions: [
    { aggregate: 'incomplete', dependencies: ['app'] },
    { aggregate: 'complete', dependencies: ['complete'] },
    { aggregate: 'incomplete_first_party_only', dependencies: ['first', 'open'] },
    { aggregate: 'unknown', dependencies: ['empty', 'service', 'unknown', 'urn:cdx:00000000-0000-4000-8000-000000000002/1#x'] },
    { aggregate: 'not_specified', dependencies: ['unstated'] },
    { aggregate: 'complete', assemblies: ['unstated'] },
  ],
}

/**
 * Statements kept as stated: one has two entries, and compositions stating
 * its dependencies complete and incomplete; app's, incomplete and unknown;
 * two's two entries are alike; app depends on the service api, whose entry
 * lists one and two.
 */
export const CYCLONEDX_STATED_TWICE: CycloneDXJsonObject = {
  bomFormat: 'CycloneDX',
  specVersion: '1.6',
  metadata: { component: { type: 'application', 'bom-ref': 'app', name: 'app' } },
  components: ['one', 'two', 'three'].map(library),
  services: [{ 'bom-ref': 'api', name: 'api' }],
  dependencies: [
    { ref: 'app', dependsOn: ['one', 'api'] },
    { ref: 'one', dependsOn: ['two'] },
    { ref: 'one', dependsOn: ['three'], provides: ['api'] },
    { ref: 'two' },
    { ref: 'two', dependsOn: [] },
    { ref: 'api', dependsOn: ['two', 'one'] },
  ],
  compositions: [
    { aggregate: 'complete', dependencies: ['one'] },
    { aggregate: 'incomplete', dependencies: ['one', 'app'] },
    { aggregate: 'unknown', dependencies: ['app'] },
  ],
}

/** No metadata.component: the BOM describes no component. */
export const CYCLONEDX_NO_ROOT: CycloneDXJsonObject = {
  bomFormat: 'CycloneDX',
  specVersion: '1.6',
  components: ['one', 'two'].map(library),
  dependencies: [{ ref: 'one', dependsOn: ['two'] }],
}

export const CYCLONEDX_DOCUMENTS: readonly (readonly [string, CycloneDXJsonObject])[] = [
  ['full', CYCLONEDX_FULL],
  ['compositions', CYCLONEDX_COMPOSITIONS],
  ['1.5', CYCLONEDX_1_5],
  ['1.7', CYCLONEDX_1_7],
  ['root unstated', CYCLONEDX_ROOT_UNSTATED],
  ['root only', CYCLONEDX_ROOT_ONLY],
  ['stated twice', CYCLONEDX_STATED_TWICE],
  ['no root', CYCLONEDX_NO_ROOT],
]

/**
 * `bom` with its inventory's `components`, its `dependencies` and each
 * `dependsOn` reversed, and each of them that is empty absent, and absent empty.
 * A signed component's members are left as they are.
 */
export function reorderedCycloneDX(bom: CycloneDXJsonObject): CycloneDXJsonObject {
  const component = (json: JsonValue): JsonValue =>
    isJsonObject(json) && json['signature'] === undefined
      ? withList(json, 'components', component)
      : json
  const metadata = bom['metadata']
  const reordered = withList(
    withList(bom, 'components', component),
    'dependencies',
    entry => (isJsonObject(entry) ? withList(entry, 'dependsOn', ref => ref) : entry),
  )
  return isJsonObject(metadata) && metadata['component'] !== undefined
    ? { ...reordered, metadata: { ...metadata, component: component(metadata['component']) } }
    : reordered
}

function withList(
  object: CycloneDXJsonObject,
  name: string,
  each: (element: JsonValue) => JsonValue,
): CycloneDXJsonObject {
  const list = object[name]
  const { [name]: _, ...rest } = object
  if (list === undefined) {
    return { ...rest, [name]: [] }
  }
  return Array.isArray(list) && list.length
    ? { ...rest, [name]: list.map(each).reverse() }
    : rest
}
