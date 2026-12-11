// Generated from cyclonedx-overlays.json by `pnpm run generate`.

import {
  compileOverlaySet,
  graphOverlayCheck,
  graphOverlayType,
} from '../graph/graph-spec.js'
import { MICRO_SBOM_SUBJECT_KINDS } from '../format/micro-sbom.generated.js'
import json from './cyclonedx-overlays.json' with { type: 'json' }

import type { GraphOverlaySpec } from '../overlay/overlay-registry.js'
import type { JsonValue } from '../util/canonical-json.js'

export type CycloneDXComponentType =
  | 'application'
  | 'framework'
  | 'library'
  | 'container'
  | 'platform'
  | 'operating-system'
  | 'device'
  | 'device-driver'
  | 'firmware'
  | 'file'
  | 'machine-learning-model'
  | 'data'
  | 'cryptographic-asset'

export const CYCLONE_DX_COMPONENT_TYPE_VALUES: readonly CycloneDXComponentType[] = [
  'application',
  'framework',
  'library',
  'container',
  'platform',
  'operating-system',
  'device',
  'device-driver',
  'firmware',
  'file',
  'machine-learning-model',
  'data',
  'cryptographic-asset',
]

export type CycloneDXComponentScope =
  | 'required'
  | 'optional'
  | 'excluded'

export const CYCLONE_DX_COMPONENT_SCOPE_VALUES: readonly CycloneDXComponentScope[] = [
  'required',
  'optional',
  'excluded',
]

export type CycloneDXHashAlg =
  | 'MD5'
  | 'SHA-1'
  | 'SHA-256'
  | 'SHA-384'
  | 'SHA-512'
  | 'SHA3-256'
  | 'SHA3-384'
  | 'SHA3-512'
  | 'BLAKE2b-256'
  | 'BLAKE2b-384'
  | 'BLAKE2b-512'
  | 'BLAKE3'
  | 'Streebog-256'
  | 'Streebog-512'

export const CYCLONE_DX_HASH_ALG_VALUES: readonly CycloneDXHashAlg[] = [
  'MD5',
  'SHA-1',
  'SHA-256',
  'SHA-384',
  'SHA-512',
  'SHA3-256',
  'SHA3-384',
  'SHA3-512',
  'BLAKE2b-256',
  'BLAKE2b-384',
  'BLAKE2b-512',
  'BLAKE3',
  'Streebog-256',
  'Streebog-512',
]

export type CycloneDXHash = { alg: CycloneDXHashAlg; content: string }

export type CycloneDXExternalReferenceType =
  | 'vcs'
  | 'issue-tracker'
  | 'website'
  | 'advisories'
  | 'bom'
  | 'mailing-list'
  | 'social'
  | 'chat'
  | 'documentation'
  | 'support'
  | 'source-distribution'
  | 'distribution'
  | 'distribution-intake'
  | 'license'
  | 'build-meta'
  | 'build-system'
  | 'release-notes'
  | 'security-contact'
  | 'model-card'
  | 'log'
  | 'configuration'
  | 'evidence'
  | 'formulation'
  | 'attestation'
  | 'threat-model'
  | 'adversary-model'
  | 'risk-assessment'
  | 'vulnerability-assertion'
  | 'exploitability-statement'
  | 'pentest-report'
  | 'static-analysis-report'
  | 'dynamic-analysis-report'
  | 'runtime-analysis-report'
  | 'component-analysis-report'
  | 'maturity-report'
  | 'certification-report'
  | 'codified-infrastructure'
  | 'quality-metrics'
  | 'poam'
  | 'electronic-signature'
  | 'digital-signature'
  | 'rfc-9116'
  | 'patent'
  | 'patent-family'
  | 'patent-assertion'
  | 'citation'
  | 'other'

export const CYCLONE_DX_EXTERNAL_REFERENCE_TYPE_VALUES: readonly CycloneDXExternalReferenceType[] = [
  'vcs',
  'issue-tracker',
  'website',
  'advisories',
  'bom',
  'mailing-list',
  'social',
  'chat',
  'documentation',
  'support',
  'source-distribution',
  'distribution',
  'distribution-intake',
  'license',
  'build-meta',
  'build-system',
  'release-notes',
  'security-contact',
  'model-card',
  'log',
  'configuration',
  'evidence',
  'formulation',
  'attestation',
  'threat-model',
  'adversary-model',
  'risk-assessment',
  'vulnerability-assertion',
  'exploitability-statement',
  'pentest-report',
  'static-analysis-report',
  'dynamic-analysis-report',
  'runtime-analysis-report',
  'component-analysis-report',
  'maturity-report',
  'certification-report',
  'codified-infrastructure',
  'quality-metrics',
  'poam',
  'electronic-signature',
  'digital-signature',
  'rfc-9116',
  'patent',
  'patent-family',
  'patent-assertion',
  'citation',
  'other',
]

export type CycloneDXProperty = { name?: string; value?: string }

export type CycloneDXExternalReference = { url: string; comment?: string; type: CycloneDXExternalReferenceType; hashes?: readonly (CycloneDXHash)[]; properties?: readonly (CycloneDXProperty)[] }

export type CycloneDXOrganizationalContact = { 'bom-ref'?: string; name?: string; email?: string; phone?: string }

export type CycloneDXPostalAddress = { 'bom-ref'?: string; country?: string; region?: string; locality?: string; postOfficeBoxNumber?: string; postalCode?: string; streetAddress?: string }

export type CycloneDXOrganizationalEntity = { 'bom-ref'?: string; name?: string; address?: CycloneDXPostalAddress; url?: readonly (string)[]; contact?: readonly (CycloneDXOrganizationalContact)[] }

export type CycloneDXOverlayValues = {
  'cyclonedx.bom': Readonly<Record<string, JsonValue>>
  'cyclonedx.type': CycloneDXComponentType
  'cyclonedx.mime-type': string
  'cyclonedx.supplier': CycloneDXOrganizationalEntity
  'cyclonedx.manufacturer': CycloneDXOrganizationalEntity
  'cyclonedx.authors': readonly (CycloneDXOrganizationalContact)[]
  'cyclonedx.author': string
  'cyclonedx.publisher': string
  'cyclonedx.group': string
  'cyclonedx.name': string
  'cyclonedx.version': string
  'cyclonedx.versionRange': string
  'cyclonedx.isExternal': boolean
  'cyclonedx.description': string
  'cyclonedx.scope': CycloneDXComponentScope
  'cyclonedx.hashes': readonly (CycloneDXHash)[]
  'cyclonedx.licenses': JsonValue
  'cyclonedx.copyright': string
  'cyclonedx.patentAssertions': JsonValue
  'cyclonedx.cpe': string
  'cyclonedx.purl': string
  'cyclonedx.omniborId': readonly (string)[]
  'cyclonedx.swhid': readonly (string)[]
  'cyclonedx.swid': JsonValue
  'cyclonedx.modified': boolean
  'cyclonedx.pedigree': JsonValue
  'cyclonedx.externalReferences': readonly (CycloneDXExternalReference)[]
  'cyclonedx.evidence': JsonValue
  'cyclonedx.releaseNotes': JsonValue
  'cyclonedx.modelCard': JsonValue
  'cyclonedx.data': JsonValue
  'cyclonedx.cryptoProperties': JsonValue
  'cyclonedx.properties': readonly (CycloneDXProperty)[]
  'cyclonedx.tags': readonly (string)[]
  'cyclonedx.signature': JsonValue
  'cyclonedx.purlIsRef': true
  'cyclonedx.parent': string
  'cyclonedx.provides': readonly (string)[]
  'cyclonedx.entry': true
}

const SET = compileOverlaySet(json, MICRO_SBOM_SUBJECT_KINDS)

const IS_CYCLONEDX_BOM = graphOverlayCheck(SET, 'cyclonedx.bom')
const IS_CYCLONEDX_TYPE = graphOverlayCheck(SET, 'cyclonedx.type')
const IS_CYCLONEDX_MIME_TYPE = graphOverlayCheck(SET, 'cyclonedx.mime-type')
const IS_CYCLONEDX_SUPPLIER = graphOverlayCheck(SET, 'cyclonedx.supplier')
const IS_CYCLONEDX_MANUFACTURER = graphOverlayCheck(SET, 'cyclonedx.manufacturer')
const IS_CYCLONEDX_AUTHORS = graphOverlayCheck(SET, 'cyclonedx.authors')
const IS_CYCLONEDX_AUTHOR = graphOverlayCheck(SET, 'cyclonedx.author')
const IS_CYCLONEDX_PUBLISHER = graphOverlayCheck(SET, 'cyclonedx.publisher')
const IS_CYCLONEDX_GROUP = graphOverlayCheck(SET, 'cyclonedx.group')
const IS_CYCLONEDX_NAME = graphOverlayCheck(SET, 'cyclonedx.name')
const IS_CYCLONEDX_VERSION = graphOverlayCheck(SET, 'cyclonedx.version')
const IS_CYCLONEDX_VERSION_RANGE = graphOverlayCheck(SET, 'cyclonedx.versionRange')
const IS_CYCLONEDX_IS_EXTERNAL = graphOverlayCheck(SET, 'cyclonedx.isExternal')
const IS_CYCLONEDX_DESCRIPTION = graphOverlayCheck(SET, 'cyclonedx.description')
const IS_CYCLONEDX_SCOPE = graphOverlayCheck(SET, 'cyclonedx.scope')
const IS_CYCLONEDX_HASHES = graphOverlayCheck(SET, 'cyclonedx.hashes')
const IS_CYCLONEDX_LICENSES = graphOverlayCheck(SET, 'cyclonedx.licenses')
const IS_CYCLONEDX_COPYRIGHT = graphOverlayCheck(SET, 'cyclonedx.copyright')
const IS_CYCLONEDX_PATENT_ASSERTIONS = graphOverlayCheck(SET, 'cyclonedx.patentAssertions')
const IS_CYCLONEDX_CPE = graphOverlayCheck(SET, 'cyclonedx.cpe')
const IS_CYCLONEDX_PURL = graphOverlayCheck(SET, 'cyclonedx.purl')
const IS_CYCLONEDX_OMNIBOR_ID = graphOverlayCheck(SET, 'cyclonedx.omniborId')
const IS_CYCLONEDX_SWHID = graphOverlayCheck(SET, 'cyclonedx.swhid')
const IS_CYCLONEDX_SWID = graphOverlayCheck(SET, 'cyclonedx.swid')
const IS_CYCLONEDX_MODIFIED = graphOverlayCheck(SET, 'cyclonedx.modified')
const IS_CYCLONEDX_PEDIGREE = graphOverlayCheck(SET, 'cyclonedx.pedigree')
const IS_CYCLONEDX_EXTERNAL_REFERENCES = graphOverlayCheck(SET, 'cyclonedx.externalReferences')
const IS_CYCLONEDX_EVIDENCE = graphOverlayCheck(SET, 'cyclonedx.evidence')
const IS_CYCLONEDX_RELEASE_NOTES = graphOverlayCheck(SET, 'cyclonedx.releaseNotes')
const IS_CYCLONEDX_MODEL_CARD = graphOverlayCheck(SET, 'cyclonedx.modelCard')
const IS_CYCLONEDX_DATA = graphOverlayCheck(SET, 'cyclonedx.data')
const IS_CYCLONEDX_CRYPTO_PROPERTIES = graphOverlayCheck(SET, 'cyclonedx.cryptoProperties')
const IS_CYCLONEDX_PROPERTIES = graphOverlayCheck(SET, 'cyclonedx.properties')
const IS_CYCLONEDX_TAGS = graphOverlayCheck(SET, 'cyclonedx.tags')
const IS_CYCLONEDX_SIGNATURE = graphOverlayCheck(SET, 'cyclonedx.signature')
const IS_CYCLONEDX_PURL_IS_REF = graphOverlayCheck(SET, 'cyclonedx.purlIsRef')
const IS_CYCLONEDX_PARENT = graphOverlayCheck(SET, 'cyclonedx.parent')
const IS_CYCLONEDX_PROVIDES = graphOverlayCheck(SET, 'cyclonedx.provides')
const IS_CYCLONEDX_ENTRY = graphOverlayCheck(SET, 'cyclonedx.entry')


export const CYCLONEDX_OVERLAY_SPECS: {
  readonly 'cyclonedx.bom': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.bom']> & {
    readonly subject: 'producer'
  }
  readonly 'cyclonedx.type': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.type']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.mime-type': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.mime-type']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.supplier': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.supplier']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.manufacturer': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.manufacturer']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.authors': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.authors']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.author': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.author']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.publisher': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.publisher']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.group': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.group']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.name': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.name']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.version': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.version']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.versionRange': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.versionRange']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.isExternal': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.isExternal']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.description': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.description']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.scope': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.scope']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.hashes': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.hashes']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.licenses': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.licenses']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.copyright': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.copyright']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.patentAssertions': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.patentAssertions']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.cpe': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.cpe']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.purl': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.purl']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.omniborId': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.omniborId']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.swhid': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.swhid']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.swid': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.swid']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.modified': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.modified']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.pedigree': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.pedigree']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.externalReferences': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.externalReferences']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.evidence': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.evidence']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.releaseNotes': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.releaseNotes']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.modelCard': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.modelCard']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.data': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.data']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.cryptoProperties': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.cryptoProperties']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.properties': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.properties']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.tags': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.tags']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.signature': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.signature']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.purlIsRef': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.purlIsRef']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.parent': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.parent']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.provides': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.provides']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'cyclonedx.entry': GraphOverlaySpec<CycloneDXOverlayValues['cyclonedx.entry']> & {
    readonly subject: 'producerPackage'
  }
} = {
  'cyclonedx.bom': {
    subject: 'producer',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.bom'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.bom'] =>
      IS_CYCLONEDX_BOM(value),
  },
  'cyclonedx.type': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.type'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.type'] =>
      IS_CYCLONEDX_TYPE(value),
  },
  'cyclonedx.mime-type': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.mime-type'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.mime-type'] =>
      IS_CYCLONEDX_MIME_TYPE(value),
  },
  'cyclonedx.supplier': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.supplier'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.supplier'] =>
      IS_CYCLONEDX_SUPPLIER(value),
  },
  'cyclonedx.manufacturer': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.manufacturer'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.manufacturer'] =>
      IS_CYCLONEDX_MANUFACTURER(value),
  },
  'cyclonedx.authors': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.authors'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.authors'] =>
      IS_CYCLONEDX_AUTHORS(value),
  },
  'cyclonedx.author': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.author'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.author'] =>
      IS_CYCLONEDX_AUTHOR(value),
  },
  'cyclonedx.publisher': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.publisher'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.publisher'] =>
      IS_CYCLONEDX_PUBLISHER(value),
  },
  'cyclonedx.group': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.group'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.group'] =>
      IS_CYCLONEDX_GROUP(value),
  },
  'cyclonedx.name': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.name'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.name'] =>
      IS_CYCLONEDX_NAME(value),
  },
  'cyclonedx.version': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.version'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.version'] =>
      IS_CYCLONEDX_VERSION(value),
  },
  'cyclonedx.versionRange': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.versionRange'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.versionRange'] =>
      IS_CYCLONEDX_VERSION_RANGE(value),
  },
  'cyclonedx.isExternal': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.isExternal'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.isExternal'] =>
      IS_CYCLONEDX_IS_EXTERNAL(value),
  },
  'cyclonedx.description': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.description'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.description'] =>
      IS_CYCLONEDX_DESCRIPTION(value),
  },
  'cyclonedx.scope': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.scope'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.scope'] =>
      IS_CYCLONEDX_SCOPE(value),
  },
  'cyclonedx.hashes': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.hashes'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.hashes'] =>
      IS_CYCLONEDX_HASHES(value),
  },
  'cyclonedx.licenses': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.licenses'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.licenses'] =>
      IS_CYCLONEDX_LICENSES(value),
  },
  'cyclonedx.copyright': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.copyright'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.copyright'] =>
      IS_CYCLONEDX_COPYRIGHT(value),
  },
  'cyclonedx.patentAssertions': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.patentAssertions'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.patentAssertions'] =>
      IS_CYCLONEDX_PATENT_ASSERTIONS(value),
  },
  'cyclonedx.cpe': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.cpe'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.cpe'] =>
      IS_CYCLONEDX_CPE(value),
  },
  'cyclonedx.purl': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.purl'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.purl'] =>
      IS_CYCLONEDX_PURL(value),
  },
  'cyclonedx.omniborId': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.omniborId'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.omniborId'] =>
      IS_CYCLONEDX_OMNIBOR_ID(value),
  },
  'cyclonedx.swhid': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.swhid'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.swhid'] =>
      IS_CYCLONEDX_SWHID(value),
  },
  'cyclonedx.swid': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.swid'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.swid'] =>
      IS_CYCLONEDX_SWID(value),
  },
  'cyclonedx.modified': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.modified'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.modified'] =>
      IS_CYCLONEDX_MODIFIED(value),
  },
  'cyclonedx.pedigree': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.pedigree'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.pedigree'] =>
      IS_CYCLONEDX_PEDIGREE(value),
  },
  'cyclonedx.externalReferences': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.externalReferences'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.externalReferences'] =>
      IS_CYCLONEDX_EXTERNAL_REFERENCES(value),
  },
  'cyclonedx.evidence': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.evidence'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.evidence'] =>
      IS_CYCLONEDX_EVIDENCE(value),
  },
  'cyclonedx.releaseNotes': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.releaseNotes'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.releaseNotes'] =>
      IS_CYCLONEDX_RELEASE_NOTES(value),
  },
  'cyclonedx.modelCard': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.modelCard'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.modelCard'] =>
      IS_CYCLONEDX_MODEL_CARD(value),
  },
  'cyclonedx.data': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.data'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.data'] =>
      IS_CYCLONEDX_DATA(value),
  },
  'cyclonedx.cryptoProperties': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.cryptoProperties'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.cryptoProperties'] =>
      IS_CYCLONEDX_CRYPTO_PROPERTIES(value),
  },
  'cyclonedx.properties': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.properties'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.properties'] =>
      IS_CYCLONEDX_PROPERTIES(value),
  },
  'cyclonedx.tags': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.tags'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.tags'] =>
      IS_CYCLONEDX_TAGS(value),
  },
  'cyclonedx.signature': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.signature'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.signature'] =>
      IS_CYCLONEDX_SIGNATURE(value),
  },
  'cyclonedx.purlIsRef': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.purlIsRef'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.purlIsRef'] =>
      IS_CYCLONEDX_PURL_IS_REF(value),
  },
  'cyclonedx.parent': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.parent'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.parent'] =>
      IS_CYCLONEDX_PARENT(value),
  },
  'cyclonedx.provides': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.provides'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.provides'] =>
      IS_CYCLONEDX_PROVIDES(value),
  },
  'cyclonedx.entry': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'cyclonedx.entry'),
    isValue: (value: unknown): value is CycloneDXOverlayValues['cyclonedx.entry'] =>
      IS_CYCLONEDX_ENTRY(value),
  },
}
