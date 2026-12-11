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

export type SPDXOverlayValues = {
  'spdx.document': Readonly<Record<string, JsonValue>>
  'spdx.relationships': readonly (JsonValue)[]
  'spdx.package': Readonly<Record<string, JsonValue>>
  'spdx.dependencies': readonly (JsonValue)[]
}

const SET = compileOverlaySet(json, MICRO_SBOM_SUBJECT_KINDS)

const IS_SPDX_DOCUMENT = graphOverlayCheck(SET, 'spdx.document')
const IS_SPDX_RELATIONSHIPS = graphOverlayCheck(SET, 'spdx.relationships')
const IS_SPDX_PACKAGE = graphOverlayCheck(SET, 'spdx.package')
const IS_SPDX_DEPENDENCIES = graphOverlayCheck(SET, 'spdx.dependencies')


export const SPDX_OVERLAY_SPECS: {
  readonly 'spdx.document': GraphOverlaySpec<SPDXOverlayValues['spdx.document']> & {
    readonly subject: 'producer'
  }
  readonly 'spdx.relationships': GraphOverlaySpec<SPDXOverlayValues['spdx.relationships']> & {
    readonly subject: 'producer'
  }
  readonly 'spdx.package': GraphOverlaySpec<SPDXOverlayValues['spdx.package']> & {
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
  'spdx.package': {
    subject: 'producerPackage',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'spdx.package'),
    isValue: (value: unknown): value is SPDXOverlayValues['spdx.package'] =>
      IS_SPDX_PACKAGE(value),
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
