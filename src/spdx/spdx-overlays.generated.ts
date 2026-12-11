// Generated from spdx-overlays.json by `pnpm run generate`.

import {
  compileOverlaySet,
  graphOverlayCheck,
  graphOverlayType,
} from '../graph/graph-spec.js'
import { MICRO_SBOM_SUBJECT_KINDS } from '../format/micro-sbom.generated.js'
import json from './spdx-overlays.json' with { type: 'json' }

import type { GraphOverlaySpec } from '../overlay/overlay-registry.js'
import type { JsonValue } from '../util/canonical-json.js'

export type SPDXPrimaryPackagePurpose =
  | 'OTHER'
  | 'INSTALL'
  | 'ARCHIVE'
  | 'FIRMWARE'
  | 'APPLICATION'
  | 'FRAMEWORK'
  | 'LIBRARY'
  | 'CONTAINER'
  | 'SOURCE'
  | 'DEVICE'
  | 'OPERATING-SYSTEM'
  | 'FILE'

export const SPDX_PRIMARY_PACKAGE_PURPOSE_VALUES: readonly SPDXPrimaryPackagePurpose[] = [
  'OTHER',
  'INSTALL',
  'ARCHIVE',
  'FIRMWARE',
  'APPLICATION',
  'FRAMEWORK',
  'LIBRARY',
  'CONTAINER',
  'SOURCE',
  'DEVICE',
  'OPERATING-SYSTEM',
  'FILE',
]

export type SPDXOverlayValues = {
  'spdx.document': Readonly<Record<string, JsonValue>>
  'spdx.relationships': readonly (JsonValue)[]
  'spdx.annotations': JsonValue
  'spdx.attributionTexts': readonly (string)[]
  'spdx.builtDate': string
  'spdx.checksums': JsonValue
  'spdx.comment': string
  'spdx.copyrightText': string
  'spdx.description': string
  'spdx.downloadLocation': string
  'spdx.externalRefs': JsonValue
  'spdx.filesAnalyzed': boolean
  'spdx.hasFiles': readonly (string)[]
  'spdx.homepage': string
  'spdx.licenseComments': string
  'spdx.licenseConcluded': string
  'spdx.licenseDeclared': string
  'spdx.licenseInfoFromFiles': readonly (string)[]
  'spdx.name': string
  'spdx.originator': string
  'spdx.packageFileName': string
  'spdx.packageVerificationCode': JsonValue
  'spdx.primaryPackagePurpose': SPDXPrimaryPackagePurpose
  'spdx.releaseDate': string
  'spdx.sourceInfo': string
  'spdx.summary': string
  'spdx.supplier': string
  'spdx.validUntilDate': string
  'spdx.versionInfo': string
  'spdx.dependencies': readonly (JsonValue)[]
}

const SET = compileOverlaySet(json, MICRO_SBOM_SUBJECT_KINDS)

const IS_SPDX_DOCUMENT = graphOverlayCheck(SET, 'spdx.document')
const IS_SPDX_RELATIONSHIPS = graphOverlayCheck(SET, 'spdx.relationships')
const IS_SPDX_ANNOTATIONS = graphOverlayCheck(SET, 'spdx.annotations')
const IS_SPDX_ATTRIBUTION_TEXTS = graphOverlayCheck(SET, 'spdx.attributionTexts')
const IS_SPDX_BUILT_DATE = graphOverlayCheck(SET, 'spdx.builtDate')
const IS_SPDX_CHECKSUMS = graphOverlayCheck(SET, 'spdx.checksums')
const IS_SPDX_COMMENT = graphOverlayCheck(SET, 'spdx.comment')
const IS_SPDX_COPYRIGHT_TEXT = graphOverlayCheck(SET, 'spdx.copyrightText')
const IS_SPDX_DESCRIPTION = graphOverlayCheck(SET, 'spdx.description')
const IS_SPDX_DOWNLOAD_LOCATION = graphOverlayCheck(SET, 'spdx.downloadLocation')
const IS_SPDX_EXTERNAL_REFS = graphOverlayCheck(SET, 'spdx.externalRefs')
const IS_SPDX_FILES_ANALYZED = graphOverlayCheck(SET, 'spdx.filesAnalyzed')
const IS_SPDX_HAS_FILES = graphOverlayCheck(SET, 'spdx.hasFiles')
const IS_SPDX_HOMEPAGE = graphOverlayCheck(SET, 'spdx.homepage')
const IS_SPDX_LICENSE_COMMENTS = graphOverlayCheck(SET, 'spdx.licenseComments')
const IS_SPDX_LICENSE_CONCLUDED = graphOverlayCheck(SET, 'spdx.licenseConcluded')
const IS_SPDX_LICENSE_DECLARED = graphOverlayCheck(SET, 'spdx.licenseDeclared')
const IS_SPDX_LICENSE_INFO_FROM_FILES = graphOverlayCheck(SET, 'spdx.licenseInfoFromFiles')
const IS_SPDX_NAME = graphOverlayCheck(SET, 'spdx.name')
const IS_SPDX_ORIGINATOR = graphOverlayCheck(SET, 'spdx.originator')
const IS_SPDX_PACKAGE_FILE_NAME = graphOverlayCheck(SET, 'spdx.packageFileName')
const IS_SPDX_PACKAGE_VERIFICATION_CODE = graphOverlayCheck(SET, 'spdx.packageVerificationCode')
const IS_SPDX_PRIMARY_PACKAGE_PURPOSE = graphOverlayCheck(SET, 'spdx.primaryPackagePurpose')
const IS_SPDX_RELEASE_DATE = graphOverlayCheck(SET, 'spdx.releaseDate')
const IS_SPDX_SOURCE_INFO = graphOverlayCheck(SET, 'spdx.sourceInfo')
const IS_SPDX_SUMMARY = graphOverlayCheck(SET, 'spdx.summary')
const IS_SPDX_SUPPLIER = graphOverlayCheck(SET, 'spdx.supplier')
const IS_SPDX_VALID_UNTIL_DATE = graphOverlayCheck(SET, 'spdx.validUntilDate')
const IS_SPDX_VERSION_INFO = graphOverlayCheck(SET, 'spdx.versionInfo')
const IS_SPDX_DEPENDENCIES = graphOverlayCheck(SET, 'spdx.dependencies')


export const SPDX_OVERLAY_SPECS: {
  readonly 'spdx.document': GraphOverlaySpec<SPDXOverlayValues['spdx.document']> & {
    readonly subject: 'producer'
  }
  readonly 'spdx.relationships': GraphOverlaySpec<SPDXOverlayValues['spdx.relationships']> & {
    readonly subject: 'producer'
  }
  readonly 'spdx.annotations': GraphOverlaySpec<SPDXOverlayValues['spdx.annotations']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.attributionTexts': GraphOverlaySpec<SPDXOverlayValues['spdx.attributionTexts']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.builtDate': GraphOverlaySpec<SPDXOverlayValues['spdx.builtDate']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.checksums': GraphOverlaySpec<SPDXOverlayValues['spdx.checksums']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.comment': GraphOverlaySpec<SPDXOverlayValues['spdx.comment']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.copyrightText': GraphOverlaySpec<SPDXOverlayValues['spdx.copyrightText']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.description': GraphOverlaySpec<SPDXOverlayValues['spdx.description']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.downloadLocation': GraphOverlaySpec<SPDXOverlayValues['spdx.downloadLocation']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.externalRefs': GraphOverlaySpec<SPDXOverlayValues['spdx.externalRefs']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.filesAnalyzed': GraphOverlaySpec<SPDXOverlayValues['spdx.filesAnalyzed']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.hasFiles': GraphOverlaySpec<SPDXOverlayValues['spdx.hasFiles']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.homepage': GraphOverlaySpec<SPDXOverlayValues['spdx.homepage']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.licenseComments': GraphOverlaySpec<SPDXOverlayValues['spdx.licenseComments']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.licenseConcluded': GraphOverlaySpec<SPDXOverlayValues['spdx.licenseConcluded']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.licenseDeclared': GraphOverlaySpec<SPDXOverlayValues['spdx.licenseDeclared']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.licenseInfoFromFiles': GraphOverlaySpec<SPDXOverlayValues['spdx.licenseInfoFromFiles']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.name': GraphOverlaySpec<SPDXOverlayValues['spdx.name']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.originator': GraphOverlaySpec<SPDXOverlayValues['spdx.originator']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.packageFileName': GraphOverlaySpec<SPDXOverlayValues['spdx.packageFileName']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.packageVerificationCode': GraphOverlaySpec<SPDXOverlayValues['spdx.packageVerificationCode']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.primaryPackagePurpose': GraphOverlaySpec<SPDXOverlayValues['spdx.primaryPackagePurpose']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.releaseDate': GraphOverlaySpec<SPDXOverlayValues['spdx.releaseDate']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.sourceInfo': GraphOverlaySpec<SPDXOverlayValues['spdx.sourceInfo']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.summary': GraphOverlaySpec<SPDXOverlayValues['spdx.summary']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.supplier': GraphOverlaySpec<SPDXOverlayValues['spdx.supplier']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.validUntilDate': GraphOverlaySpec<SPDXOverlayValues['spdx.validUntilDate']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.versionInfo': GraphOverlaySpec<SPDXOverlayValues['spdx.versionInfo']> & {
    readonly subject: 'producerPackage'
  }
  readonly 'spdx.dependencies': GraphOverlaySpec<SPDXOverlayValues['spdx.dependencies']> & {
    readonly subject: 'producerPackage'
  }
} = {
  'spdx.document': {
    subject: 'producer',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.document'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.document'] =>
      IS_SPDX_DOCUMENT(value),
  },
  'spdx.relationships': {
    subject: 'producer',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.relationships'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.relationships'] =>
      IS_SPDX_RELATIONSHIPS(value),
  },
  'spdx.annotations': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.annotations'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.annotations'] =>
      IS_SPDX_ANNOTATIONS(value),
  },
  'spdx.attributionTexts': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.attributionTexts'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.attributionTexts'] =>
      IS_SPDX_ATTRIBUTION_TEXTS(value),
  },
  'spdx.builtDate': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.builtDate'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.builtDate'] =>
      IS_SPDX_BUILT_DATE(value),
  },
  'spdx.checksums': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.checksums'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.checksums'] =>
      IS_SPDX_CHECKSUMS(value),
  },
  'spdx.comment': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.comment'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.comment'] =>
      IS_SPDX_COMMENT(value),
  },
  'spdx.copyrightText': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.copyrightText'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.copyrightText'] =>
      IS_SPDX_COPYRIGHT_TEXT(value),
  },
  'spdx.description': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.description'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.description'] =>
      IS_SPDX_DESCRIPTION(value),
  },
  'spdx.downloadLocation': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.downloadLocation'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.downloadLocation'] =>
      IS_SPDX_DOWNLOAD_LOCATION(value),
  },
  'spdx.externalRefs': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.externalRefs'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.externalRefs'] =>
      IS_SPDX_EXTERNAL_REFS(value),
  },
  'spdx.filesAnalyzed': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.filesAnalyzed'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.filesAnalyzed'] =>
      IS_SPDX_FILES_ANALYZED(value),
  },
  'spdx.hasFiles': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.hasFiles'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.hasFiles'] =>
      IS_SPDX_HAS_FILES(value),
  },
  'spdx.homepage': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.homepage'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.homepage'] =>
      IS_SPDX_HOMEPAGE(value),
  },
  'spdx.licenseComments': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.licenseComments'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.licenseComments'] =>
      IS_SPDX_LICENSE_COMMENTS(value),
  },
  'spdx.licenseConcluded': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.licenseConcluded'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.licenseConcluded'] =>
      IS_SPDX_LICENSE_CONCLUDED(value),
  },
  'spdx.licenseDeclared': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.licenseDeclared'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.licenseDeclared'] =>
      IS_SPDX_LICENSE_DECLARED(value),
  },
  'spdx.licenseInfoFromFiles': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.licenseInfoFromFiles'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.licenseInfoFromFiles'] =>
      IS_SPDX_LICENSE_INFO_FROM_FILES(value),
  },
  'spdx.name': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.name'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.name'] =>
      IS_SPDX_NAME(value),
  },
  'spdx.originator': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.originator'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.originator'] =>
      IS_SPDX_ORIGINATOR(value),
  },
  'spdx.packageFileName': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.packageFileName'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.packageFileName'] =>
      IS_SPDX_PACKAGE_FILE_NAME(value),
  },
  'spdx.packageVerificationCode': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.packageVerificationCode'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.packageVerificationCode'] =>
      IS_SPDX_PACKAGE_VERIFICATION_CODE(value),
  },
  'spdx.primaryPackagePurpose': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.primaryPackagePurpose'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.primaryPackagePurpose'] =>
      IS_SPDX_PRIMARY_PACKAGE_PURPOSE(value),
  },
  'spdx.releaseDate': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.releaseDate'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.releaseDate'] =>
      IS_SPDX_RELEASE_DATE(value),
  },
  'spdx.sourceInfo': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.sourceInfo'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.sourceInfo'] =>
      IS_SPDX_SOURCE_INFO(value),
  },
  'spdx.summary': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.summary'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.summary'] =>
      IS_SPDX_SUMMARY(value),
  },
  'spdx.supplier': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.supplier'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.supplier'] =>
      IS_SPDX_SUPPLIER(value),
  },
  'spdx.validUntilDate': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.validUntilDate'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.validUntilDate'] =>
      IS_SPDX_VALID_UNTIL_DATE(value),
  },
  'spdx.versionInfo': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.versionInfo'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.versionInfo'] =>
      IS_SPDX_VERSION_INFO(value),
  },
  'spdx.dependencies': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.dependencies'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.dependencies'] =>
      IS_SPDX_DEPENDENCIES(value),
  },
}
