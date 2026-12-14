import { refuseNonIJsonString } from '../util/canonical-json.js'
import { FACTS_SBOM_NAME, FACTS_SBOM_VERSION } from './document.js'
import { engine } from '../engine/engine.js'
import { graphOverlayEngineError } from '../overlay/document-overlays.js'

import type { FactsSBOMListFlags } from './document.js'
import type { FactsSBOMOverlays } from '../overlay/overlay.js'
import type { GraphDeclarationRecord } from '../overlay/overlay-declarations.js'

export type FactsSBOMReadableOverlays = { [name: string]: unknown }

/** A subject's values: `claims` holds each single-valued overlay it has several claims of, as their list (§8 Claims). */
export type FactsSBOMReadableValues = {
  overlays?: FactsSBOMReadableOverlays
  claims?: FactsSBOMReadableOverlays
}

/** A declaration record without its type, `uses` indices into `declarations`. */
export type FactsSBOMReadableDeclaration = GraphDeclarationRecord

export type FactsSBOMReadablePackage = {
  id: string
} & FactsSBOMReadableValues

/** Values of a subject listed only for them: one member at least. */
export type FactsSBOMReadableSomeValues =
  | { overlays: FactsSBOMReadableOverlays; claims?: FactsSBOMReadableOverlays }
  | { overlays?: FactsSBOMReadableOverlays; claims: FactsSBOMReadableOverlays }

export type FactsSBOMReadablePackageValues = {
  package: { id: string }
} & FactsSBOMReadableSomeValues

export type FactsSBOMReadableDependencyValues = {
  dependency: number
} & FactsSBOMReadableSomeValues

export type FactsSBOMReadableReplacement = { from: number; to: number }

export type FactsSBOMReadableDependency = ({ member: string } | { package: FactsSBOMReadablePackage }) & {
  dependsOn?: number[]
} & FactsSBOMListFlags

export type FactsSBOMReadableDependencyGroup = {
  name: string
  direct?: number[]
  replacements?: FactsSBOMReadableReplacement[]
  uses?: FactsSBOMReadableDependencyValues[]
} & FactsSBOMReadableValues &
  FactsSBOMListFlags

export type FactsSBOMReadableMember = {
  key: string
  package?: FactsSBOMReadablePackage
  dependencyGroups?: FactsSBOMReadableDependencyGroup[]
  dependencies?: FactsSBOMReadableDependencyValues[]
} & FactsSBOMReadableValues

export type FactsSBOMReadableWorkspace = {
  root: string
  members: FactsSBOMReadableMember[]
  dependencies?: FactsSBOMReadableDependency[]
  unreached?: number[]
} & FactsSBOMReadableValues

export type FactsSBOMReadableProducer = {
  tool: string
  source?: string
  run?: string
  workspaces: FactsSBOMReadableWorkspace[]
} & FactsSBOMReadableValues

export type FactsSBOMReadable = {
  spec: typeof FACTS_SBOM_NAME
  encoding: 'readable'
  version: typeof FACTS_SBOM_VERSION
  declarations?: FactsSBOMReadableDeclaration[]
  producers: FactsSBOMReadableProducer[]
  packages?: FactsSBOMReadablePackageValues[]
}

/** The readable form of §3a. */
export async function factsSBOMReadable<P, Values>(
  overlays: FactsSBOMOverlays<P, Values>,
): Promise<FactsSBOMReadable> {
  const pieces: string[] = []
  for await (const piece of overlays.readableChunks(1 << 24)) {
    pieces.push(piece)
  }
  const readable: FactsSBOMReadable = JSON.parse(pieces.join(''))
  return readable
}

/**
 * JSON, each object and list on one line where it fits in 80 columns.
 * Overlay values have their members in code-unit order, whatever order the
 * host gave them in.
 */
export function readableText(readable: FactsSBOMReadable): string {
  const text = JSON.stringify(readable, jsonOnly)
  try {
    return engine().layOutReadableText(text)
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
