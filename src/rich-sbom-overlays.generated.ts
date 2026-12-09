// Generated from rich-sbom-overlays.json by `pnpm run generate`.

import { compileOverlaySet, graphOverlayCheck } from './graph-spec.js'
import { RICH_SBOM_SUBJECT_KINDS } from './rich-sbom.generated.js'
import json from './rich-sbom-overlays.json' with { type: 'json' }

import type { RichSBOMOverlaySpec } from './overlay-registry.js'

export type RichSBOMGeneratedBy = { name: string; version?: string }

// `file` is relative to the producer's input.
export type RichSBOMLocation = { file: string; start?: number; end?: number }

export type RichSBOMOverlayValues = {
  producer: RichSBOMGeneratedBy
  environment: Readonly<Record<string, string>>
  definedAt: RichSBOMLocation
  declarations: RichSBOMLocation
  writtenAt: RichSBOMLocation
}

const SET = compileOverlaySet(json, RICH_SBOM_SUBJECT_KINDS)

const IS_PRODUCER = graphOverlayCheck(SET, 'producer')
const IS_ENVIRONMENT = graphOverlayCheck(SET, 'environment')
const IS_DEFINED_AT = graphOverlayCheck(SET, 'definedAt')
const IS_DECLARATIONS = graphOverlayCheck(SET, 'declarations')
const IS_WRITTEN_AT = graphOverlayCheck(SET, 'writtenAt')

export const RICH_SBOM_OVERLAY_SPECS: {
  readonly producer: RichSBOMOverlaySpec<RichSBOMOverlayValues['producer']> & {
    readonly subject: 'producer'
  }
  readonly environment: RichSBOMOverlaySpec<RichSBOMOverlayValues['environment']> & {
    readonly subject: 'workspace'
  }
  readonly definedAt: RichSBOMOverlaySpec<RichSBOMOverlayValues['definedAt']> & {
    readonly subject: 'member'
  }
  readonly declarations: RichSBOMOverlaySpec<RichSBOMOverlayValues['declarations']> & {
    readonly subject: 'memberDependency'
  }
  readonly writtenAt: RichSBOMOverlaySpec<RichSBOMOverlayValues['writtenAt']> & {
    readonly subject: 'memberDependency'
  }
} = {
  producer: {
    subject: 'producer',
    repeatable: false,
    written: true,
    isValue: (value: unknown): value is RichSBOMOverlayValues['producer'] =>
      IS_PRODUCER(value),
  },
  environment: {
    subject: 'workspace',
    repeatable: false,
    written: true,
    isValue: (value: unknown): value is RichSBOMOverlayValues['environment'] =>
      IS_ENVIRONMENT(value),
  },
  definedAt: {
    subject: 'member',
    repeatable: true,
    written: true,
    isValue: (value: unknown): value is RichSBOMOverlayValues['definedAt'] =>
      IS_DEFINED_AT(value),
  },
  declarations: {
    subject: 'memberDependency',
    repeatable: true,
    written: true,
    isValue: (value: unknown): value is RichSBOMOverlayValues['declarations'] =>
      IS_DECLARATIONS(value),
  },
  writtenAt: {
    subject: 'memberDependency',
    repeatable: true,
    written: true,
    isValue: (value: unknown): value is RichSBOMOverlayValues['writtenAt'] =>
      IS_WRITTEN_AT(value),
  },
}
