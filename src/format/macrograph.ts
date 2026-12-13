import { refuseNonIJsonString } from '../util/canonical-json.js'
import { MICRO_SBOM_NAME, MICRO_SBOM_VERSION } from './document.js'
import { engine } from '../engine/engine.js'
import { graphOverlayEngineError } from '../overlay/document-overlays.js'

import type { MicroSBOMListFlags } from './document.js'
import type { MicroSBOMOverlays } from '../overlay/overlay.js'
import type { GraphDeclarationRecord } from '../overlay/overlay-declarations.js'

export type MicroSBOMMacrographOverlays = { [name: string]: unknown }

/** A subject's values: `claims` holds each single-valued overlay it has several claims of, as their list (§8 Claims). */
export type MicroSBOMMacrographValues = {
  overlays?: MicroSBOMMacrographOverlays
  claims?: MicroSBOMMacrographOverlays
}

/** A declaration record without its type, `uses` indices into `declarations`. */
export type MicroSBOMMacrographDeclaration = GraphDeclarationRecord

export type MicroSBOMMacrographPackage = {
  id: string
} & MicroSBOMMacrographValues

/** Values of a subject listed only for them: one member at least. */
export type MicroSBOMMacrographSomeValues =
  | { overlays: MicroSBOMMacrographOverlays; claims?: MicroSBOMMacrographOverlays }
  | { overlays?: MicroSBOMMacrographOverlays; claims: MicroSBOMMacrographOverlays }

export type MicroSBOMMacrographPackageValues = {
  package: { id: string }
} & MicroSBOMMacrographSomeValues

export type MicroSBOMMacrographDependencyValues = {
  dependency: number
} & MicroSBOMMacrographSomeValues

export type MicroSBOMMacrographReplacement = { from: number; to: number }

export type MicroSBOMMacrographDependency =
  | { member: string; dependsOn?: number[] }
  | ({
      package: MicroSBOMMacrographPackage
      dependsOn?: number[]
    } & MicroSBOMListFlags)

export type MicroSBOMMacrographDependencyGroup = {
  name: string
  direct?: number[]
  replacements?: MicroSBOMMacrographReplacement[]
  uses?: MicroSBOMMacrographDependencyValues[]
} & MicroSBOMMacrographValues &
  MicroSBOMListFlags

export type MicroSBOMMacrographMember = {
  key: string
  package?: MicroSBOMMacrographPackage
  dependencyGroups?: MicroSBOMMacrographDependencyGroup[]
  dependencies?: MicroSBOMMacrographDependencyValues[]
} & MicroSBOMMacrographValues

export type MicroSBOMMacrographWorkspace = {
  root: string
  members: MicroSBOMMacrographMember[]
  dependencies?: MicroSBOMMacrographDependency[]
  unreached?: number[]
} & MicroSBOMMacrographValues

export type MicroSBOMMacrographProducer = {
  tool: string
  source?: string
  run?: string
  workspaces: MicroSBOMMacrographWorkspace[]
} & MicroSBOMMacrographValues

export type MicroSBOMMacrograph = {
  spec: typeof MICRO_SBOM_NAME
  encoding: 'macrograph'
  version: typeof MICRO_SBOM_VERSION
  declarations?: MicroSBOMMacrographDeclaration[]
  producers: MicroSBOMMacrographProducer[]
  packages?: MicroSBOMMacrographPackageValues[]
}

/** The macrograph of §3a. */
export async function microSBOMMacrograph<P, Values>(
  overlays: MicroSBOMOverlays<P, Values>,
): Promise<MicroSBOMMacrograph> {
  const pieces: string[] = []
  for await (const piece of overlays.macrographChunks(1 << 24)) {
    pieces.push(piece)
  }
  const macrograph: MicroSBOMMacrograph = JSON.parse(pieces.join(''))
  return macrograph
}

/**
 * JSON, each object and list on one line where it fits in 80 columns.
 * Overlay values have their members in code-unit order, whatever order the
 * host gave them in.
 */
export function macrographText(macrograph: MicroSBOMMacrograph): string {
  const text = JSON.stringify(macrograph, jsonOnly)
  try {
    return engine().layOutMacrographText(text)
  } catch (error) {
    throw graphOverlayEngineError(error)
  }
}

// Refuses, as `canonicalJson` does, what `JSON.stringify` would write as null or leave out.
function jsonOnly(this: unknown, key: string, value: unknown): unknown {
  if (Array.isArray(this)) {
    if (value === undefined) {
      throw new TypeError('An array element is undefined')
    }
  } else {
    refuseNonIJsonString(key)
  }
  switch (typeof value) {
    case 'number':
      if (!Number.isFinite(value)) {
        throw new TypeError(`${value} is not a JSON number`)
      }
      return value
    case 'string':
      refuseNonIJsonString(value)
      return value
    case 'boolean':
    case 'object':
    case 'undefined':
      return value
    default:
      throw new TypeError(`A ${typeof value} is not JSON`)
  }
}
