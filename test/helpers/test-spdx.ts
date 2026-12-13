import { isJsonObject } from '../../src/util/canonical-json.js'

import type { SPDXJsonObject } from '../../src/spdx/spdx-document.js'
import type { JsonValue } from '../../src/util/canonical-json.js'

export const SPDX_NAMESPACE = 'https://example.com/spdxdocs/app-1.0.0-00000000-0000-4000-8000-000000000001'

const CREATION_INFO = {
  created: '2000-01-01T00:00:00Z',
  creators: ['Tool: example-1.0', 'Organization: Example'],
}

function pkg(name: string, version: string, members: SPDXJsonObject = {}): SPDXJsonObject {
  return {
    SPDXID: `SPDXRef-${name}`,
    name,
    versionInfo: version,
    downloadLocation: 'NOASSERTION',
    externalRefs: [
      {
        referenceCategory: 'PACKAGE-MANAGER',
        referenceType: 'purl',
        referenceLocator: `pkg:npm/${name}@${version}`,
      },
    ],
    ...members,
  }
}

function element(id: string): string {
  return id === 'NONE' || id === 'NOASSERTION' || id.startsWith('SPDXRef-') || id.startsWith('DocumentRef-')
    ? id
    : `SPDXRef-${id}`
}

function relationship(a: string, type: string, b: string, comment?: string): SPDXJsonObject {
  return {
    spdxElementId: element(a),
    relationshipType: type,
    relatedSpdxElement: element(b),
    ...(comment === undefined ? {} : { comment }),
  }
}

/**
 * app → alpha, beta (dev), iota; alpha → beta, eps (NOASSERTION);
 * beta → alpha, gamma; gamma → delta, stated twice; delta → zeta (NONE);
 * iota → app. Not reached from app: eta → theta, and kappa.
 */
export const SPDX_FULL: SPDXJsonObject = {
  spdxVersion: 'SPDX-2.3',
  dataLicense: 'CC0-1.0',
  SPDXID: 'SPDXRef-DOCUMENT',
  name: 'app',
  documentNamespace: SPDX_NAMESPACE,
  creationInfo: CREATION_INFO,
  comment: 'A synthetic document.',
  externalDocumentRefs: [
    {
      externalDocumentId: 'DocumentRef-other',
      spdxDocument: 'https://example.com/spdxdocs/other-00000000-0000-4000-8000-000000000002',
      checksum: { algorithm: 'SHA1', checksumValue: 'd6a770ba38583ed4bb4525bd96e50461655d2758' },
    },
  ],
  documentDescribes: ['SPDXRef-app'],
  packages: [
    pkg('app', '1.0.0', {
      primaryPackagePurpose: 'APPLICATION',
      filesAnalyzed: true,
      hasFiles: ['SPDXRef-readme'],
      packageVerificationCode: { packageVerificationCodeValue: 'd6a770ba38583ed4bb4525bd96e50461655d2758' },
      licenseConcluded: 'MIT',
      licenseDeclared: 'MIT',
      licenseInfoFromFiles: ['MIT'],
      copyrightText: 'NOASSERTION',
      supplier: 'Organization: Example',
      annotations: [
        {
          annotationDate: '2000-01-01T00:00:00Z',
          annotationType: 'REVIEW',
          annotator: 'Person: Reviewer',
          comment: 'Looked at.',
        },
      ],
    }),
    pkg('alpha', '1.0.0', {
      checksums: [{ algorithm: 'SHA256', checksumValue: '0000000000000000000000000000000000000000000000000000000000000001' }],
      attributionTexts: ['first', 'second'],
    }),
    pkg('beta', '2.0.0'),
    pkg('gamma', '3.0.0', { homepage: 'https://example.com/gamma' }),
    pkg('delta', '1.0.0'),
    pkg('eps', '1.0.0'),
    pkg('zeta', '1.0.0'),
    pkg('eta', '1.0.0'),
    pkg('theta', '1.0.0'),
    pkg('iota', '1.0.0'),
    pkg('kappa', '1.0.0', { filesAnalyzed: false }),
  ],
  files: [
    {
      SPDXID: 'SPDXRef-readme',
      fileName: './README.md',
      checksums: [{ algorithm: 'SHA1', checksumValue: 'd6a770ba38583ed4bb4525bd96e50461655d2758' }],
      fileTypes: ['DOCUMENTATION', 'TEXT'],
    },
  ],
  snippets: [
    {
      SPDXID: 'SPDXRef-snippet',
      name: 'lines',
      snippetFromFile: 'SPDXRef-readme',
      ranges: [
        {
          startPointer: { reference: 'SPDXRef-readme', lineNumber: 1 },
          endPointer: { reference: 'SPDXRef-readme', lineNumber: 2 },
        },
      ],
    },
  ],
  hasExtractedLicensingInfos: [{ licenseId: 'LicenseRef-one', extractedText: 'One.' }],
  relationships: [
    relationship('SPDXRef-DOCUMENT', 'DESCRIBES', 'app'),
    relationship('app', 'DEPENDS_ON', 'alpha'),
    relationship('beta', 'DEV_DEPENDENCY_OF', 'app', 'Only to develop it.'),
    relationship('app', 'DEPENDS_ON', 'iota'),
    relationship('alpha', 'DEPENDS_ON', 'beta'),
    relationship('alpha', 'DEPENDS_ON', 'eps'),
    relationship('eps', 'DEPENDS_ON', 'NOASSERTION'),
    relationship('beta', 'DEPENDS_ON', 'alpha'),
    relationship('beta', 'DEPENDS_ON', 'alpha'),
    relationship('gamma', 'DEPENDENCY_OF', 'beta'),
    relationship('gamma', 'DEPENDS_ON', 'delta'),
    relationship('delta', 'TEST_DEPENDENCY_OF', 'gamma'),
    relationship('zeta', 'RUNTIME_DEPENDENCY_OF', 'delta'),
    relationship('zeta', 'DEPENDS_ON', 'NONE'),
    relationship('iota', 'DEPENDS_ON', 'app'),
    relationship('theta', 'OPTIONAL_DEPENDENCY_OF', 'eta'),
    relationship('kappa', 'DEPENDENCY_OF', 'NOASSERTION'),
    relationship('app', 'CONTAINS', 'readme'),
    relationship('app', 'HAS_PREREQUISITE', 'kappa'),
    relationship('alpha', 'STATIC_LINK', 'beta'),
    relationship('readme', 'GENERATED_FROM', 'app'),
    relationship('app', 'OTHER', 'DocumentRef-other:SPDXRef-x', 'Named elsewhere.'),
  ],
}

/** The root states no dependencies. */
export const SPDX_ROOT_ONLY: SPDXJsonObject = {
  spdxVersion: 'SPDX-2.3',
  dataLicense: 'CC0-1.0',
  SPDXID: 'SPDXRef-DOCUMENT',
  name: 'one',
  documentNamespace: 'https://example.com/spdxdocs/one-00000000-0000-4000-8000-000000000003',
  creationInfo: CREATION_INFO,
  packages: [pkg('one', '1.0.0')],
  relationships: [relationship('one', 'DESCRIBED_BY', 'SPDXRef-DOCUMENT')],
}

/** The root's dependencies are unknown, and what it lists has none stated. */
export const SPDX_ROOT_UNKNOWN: SPDXJsonObject = {
  ...SPDX_ROOT_ONLY,
  documentNamespace: 'https://example.com/spdxdocs/one-00000000-0000-4000-8000-000000000004',
  packages: [pkg('one', '1.0.0'), pkg('two', '1.0.0')],
  relationships: [
    relationship('SPDXRef-DOCUMENT', 'DESCRIBES', 'one'),
    relationship('one', 'DEPENDS_ON', 'NOASSERTION'),
  ],
}

/** NOASSERTION beside stated dependencies: one → two, and more may exist; two → three, likewise. */
export const SPDX_NOASSERTION_BESIDE: SPDXJsonObject = {
  ...SPDX_ROOT_ONLY,
  documentNamespace: 'https://example.com/spdxdocs/one-00000000-0000-4000-8000-000000000005',
  packages: [pkg('one', '1.0.0'), pkg('two', '1.0.0'), pkg('three', '1.0.0'), pkg('four', '1.0.0')],
  relationships: [
    relationship('SPDXRef-DOCUMENT', 'DESCRIBES', 'one'),
    relationship('one', 'DEPENDS_ON', 'two'),
    relationship('one', 'DEPENDS_ON', 'NOASSERTION'),
    relationship('three', 'RUNTIME_DEPENDENCY_OF', 'two'),
    relationship('two', 'DEPENDS_ON', 'NOASSERTION'),
    relationship('three', 'DEPENDS_ON', 'four'),
    relationship('three', 'DEPENDS_ON', 'NOASSERTION'),
  ],
}

/**
 * Statements kept as stated: the document describes one, two and the file f;
 * one depends on NONE and on three; two on NONE and NOASSERTION; three on f
 * and on an element of another document.
 */
export const SPDX_STATED_TWICE: SPDXJsonObject = {
  ...SPDX_ROOT_ONLY,
  documentNamespace: 'https://example.com/spdxdocs/one-00000000-0000-4000-8000-000000000006',
  externalDocumentRefs: [
    {
      externalDocumentId: 'DocumentRef-other',
      spdxDocument: 'https://example.com/spdxdocs/other-00000000-0000-4000-8000-000000000002',
      checksum: { algorithm: 'SHA1', checksumValue: '0000000000000000000000000000000000000001' },
    },
  ],
  packages: [pkg('one', '1.0.0'), pkg('two', '1.0.0'), pkg('three', '1.0.0')],
  files: [{ SPDXID: 'SPDXRef-f', fileName: './f', checksums: [{ algorithm: 'SHA1', checksumValue: '0000000000000000000000000000000000000002' }] }],
  documentDescribes: ['SPDXRef-two'],
  relationships: [
    relationship('SPDXRef-DOCUMENT', 'DESCRIBES', 'one'),
    relationship('SPDXRef-DOCUMENT', 'DESCRIBES', 'f'),
    relationship('one', 'DEPENDS_ON', 'NONE'),
    relationship('one', 'DEPENDS_ON', 'three'),
    relationship('two', 'DEPENDS_ON', 'NONE'),
    relationship('two', 'DEPENDS_ON', 'NOASSERTION'),
    relationship('three', 'DEPENDS_ON', 'f'),
    relationship('three', 'DEPENDS_ON', 'DocumentRef-other:SPDXRef-x'),
  ],
}

/** No package is described: one → two. */
export const SPDX_NONE_DESCRIBED: SPDXJsonObject = {
  ...SPDX_ROOT_ONLY,
  documentNamespace: 'https://example.com/spdxdocs/one-00000000-0000-4000-8000-000000000007',
  packages: [pkg('one', '1.0.0'), pkg('two', '1.0.0')],
  relationships: [relationship('one', 'DEPENDS_ON', 'two')],
}

export const SPDX_DOCUMENTS: readonly (readonly [string, SPDXJsonObject])[] = [
  ['NOASSERTION beside dependencies', SPDX_NOASSERTION_BESIDE],
  ['full', SPDX_FULL],
  ['root only', SPDX_ROOT_ONLY],
  ['root unknown', SPDX_ROOT_UNKNOWN],
  ['stated twice', SPDX_STATED_TWICE],
  ['none described', SPDX_NONE_DESCRIBED],
]

/** `json` with every list reversed, each empty one absent and absent `annotations` empty. */
export function reorderedSPDX(json: SPDXJsonObject): SPDXJsonObject {
  const reordered = (value: JsonValue): JsonValue => {
    if (Array.isArray(value)) {
      const list: readonly JsonValue[] = value
      return [...list].reverse().map(reordered)
    }
    if (!isJsonObject(value)) {
      return value
    }
    const members = Object.entries(value).flatMap(([name, member]): [string, JsonValue][] =>
      Array.isArray(member) && member.length === 0 ? [] : [[name, reordered(member)]],
    )
    return Object.fromEntries('SPDXID' in value && !('annotations' in value)
      ? [...members, ['annotations', []]]
      : members)
  }
  const result = reordered(json)
  if (!isJsonObject(result)) {
    throw new Error('A document is an object')
  }
  return result
}
