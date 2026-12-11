// Generated from micro-sbom-overlays.json by `pnpm run generate`.

import {
  compileOverlaySet,
  graphOverlayCheck,
  graphOverlayType,
} from '../graph/graph-spec.js'
import { MICRO_SBOM_SUBJECT_KINDS } from '../format/micro-sbom.generated.js'
import json from './micro-sbom-overlays.json' with { type: 'json' }

import type { GraphOverlaySpec } from './overlay-registry.js'

export type MicroSBOMGeneratedBy = { name: string; version?: string }

// `file` is relative to the producer's input.
export type MicroSBOMLocation = { file: string; start?: number; end?: number }

export type MicroSBOMOverlayValues = {
  producer: MicroSBOMGeneratedBy
  environment: Readonly<Record<string, string>>
  definedAt: MicroSBOMLocation
  declarations: MicroSBOMLocation
  writtenAt: MicroSBOMLocation
}

const SET = compileOverlaySet(json, MICRO_SBOM_SUBJECT_KINDS)

const IS_PRODUCER = graphOverlayCheck(SET, 'producer')
const IS_ENVIRONMENT = graphOverlayCheck(SET, 'environment')
const IS_DEFINED_AT = graphOverlayCheck(SET, 'definedAt')
const IS_DECLARATIONS = graphOverlayCheck(SET, 'declarations')
const IS_WRITTEN_AT = graphOverlayCheck(SET, 'writtenAt')


export const MICRO_SBOM_OVERLAY_SPECS: {
  readonly producer: GraphOverlaySpec<MicroSBOMOverlayValues['producer']> & {
    readonly subject: 'producer'
  }
  readonly environment: GraphOverlaySpec<MicroSBOMOverlayValues['environment']> & {
    readonly subject: 'workspace'
  }
  readonly definedAt: GraphOverlaySpec<MicroSBOMOverlayValues['definedAt']> & {
    readonly subject: 'member'
  }
  readonly declarations: GraphOverlaySpec<MicroSBOMOverlayValues['declarations']> & {
    readonly subject: 'memberDependency'
  }
  readonly writtenAt: GraphOverlaySpec<MicroSBOMOverlayValues['writtenAt']> & {
    readonly subject: 'memberDependency'
  }
} = {
  producer: {
    subject: 'producer',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'producer'),
    isValue: (value: unknown): value is MicroSBOMOverlayValues['producer'] =>
      IS_PRODUCER(value),
  },
  environment: {
    subject: 'workspace',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'environment'),
    isValue: (value: unknown): value is MicroSBOMOverlayValues['environment'] =>
      IS_ENVIRONMENT(value),
  },
  definedAt: {
    subject: 'member',
    repeatable: true,
    written: true,
    value: graphOverlayType(SET, 'definedAt'),
    isValue: (value: unknown): value is MicroSBOMOverlayValues['definedAt'] =>
      IS_DEFINED_AT(value),
  },
  declarations: {
    subject: 'memberDependency',
    repeatable: true,
    written: true,
    value: graphOverlayType(SET, 'declarations'),
    isValue: (value: unknown): value is MicroSBOMOverlayValues['declarations'] =>
      IS_DECLARATIONS(value),
  },
  writtenAt: {
    subject: 'memberDependency',
    repeatable: true,
    written: true,
    value: graphOverlayType(SET, 'writtenAt'),
    isValue: (value: unknown): value is MicroSBOMOverlayValues['writtenAt'] =>
      IS_WRITTEN_AT(value),
  },
}
