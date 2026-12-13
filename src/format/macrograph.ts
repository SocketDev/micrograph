import { canonicalJson, refuseNonIJsonString } from '../util/canonical-json.js'
import { MICRO_SBOM_NAME, MICRO_SBOM_VERSION, isObject } from './document.js'
import { engine } from '../engine/engine.js'
import { graphOverlayEngineError } from '../overlay/document-overlays.js'

import type { MicroSBOMListFlags } from './document.js'
import type { MicroSBOMOverlays } from '../overlay/overlay.js'
import type { GraphDeclarationRecord } from '../overlay/overlay-declarations.js'
import type { GraphTreeMeter } from '../overlay/subject-index.js'
import type { NativeMacrograph } from '../query/graph-query-native.js'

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

/** `overlays` and `claims` as given, none where neither has members. */
export function macrographSomeValues(
  overlays: MicroSBOMMacrographOverlays | undefined,
  claims: MicroSBOMMacrographOverlays | undefined,
): MicroSBOMMacrographSomeValues | undefined {
  if (overlays) {
    return claims ? { overlays, claims } : { overlays }
  }
  return claims ? { claims } : undefined
}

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

/** Where `macrograph` differs from the one `overlays` writes, if anywhere. */
export async function macrographDifference<P, Values>(
  overlays: MicroSBOMOverlays<P, Values>,
  macrograph: MicroSBOMMacrograph,
  meter: GraphTreeMeter,
): Promise<string | undefined> {
  const written = await overlays.writtenMacrograph(meter)
  try {
    return await rootDifference(written, macrograph)
  } catch (error) {
    throw graphOverlayEngineError(error)
  } finally {
    written.close()
  }
}

// As `difference`, reading a written list an element at a time.
async function rootDifference(written: NativeMacrograph, given: unknown): Promise<string | undefined> {
  if (!isObject(given)) {
    return ''
  }
  const parsed = (text: string | null): unknown => (text === null ? undefined : JSON.parse(text))
  for (const name of new Set([...written.members(), ...Object.keys(given)])) {
    const at = `.${name}`
    const value = given[name]
    const length = written.length(name)
    if (length === null) {
      const found = difference(parsed(await written.json(name, null)), value, at)
      if (found !== undefined) {
        return found
      }
      continue
    }
    if (!Array.isArray(value)) {
      return at
    }
    const elements: unknown[] = value
    for (let index = 0; index < length; index++) {
      const found = difference(parsed(await written.json(name, index)), elements[index], `${at}[${index}]`)
      if (found !== undefined) {
        return found
      }
    }
    if (length !== elements.length) {
      return `${at}[${length}]`
    }
  }
  return undefined
}

function difference(
  written: unknown,
  given: unknown,
  at: string,
): string | undefined {
  if (typeof written !== 'object' || written === null) {
    return written === given ? undefined : at
  }
  if (Array.isArray(written)) {
    if (!Array.isArray(given)) {
      return at
    }
    const elements: unknown[] = given
    const listed: unknown[] = written
    for (const [index, element] of listed.entries()) {
      const found = difference(element, elements[index], `${at}[${index}]`)
      if (found !== undefined) {
        return found
      }
    }
    return listed.length === elements.length ? undefined : `${at}[${listed.length}]`
  }
  if (!isObject(written) || !isObject(given)) {
    return at
  }
  const names = new Set([...Object.keys(written), ...Object.keys(given)])
  for (const name of names) {
    const path = `${at}.${name}`
    const found =
      name === 'overlays' || name === 'claims'
        ? sameJson(written[name], given[name], path)
        : difference(written[name], given[name], path)
    if (found !== undefined) {
      return found
    }
  }
  return undefined
}

function sameJson(
  written: unknown,
  given: unknown,
  at: string,
): string | undefined {
  const same =
    written !== undefined &&
    given !== undefined &&
    (identical(written, given) ||
      canonicalJson(written) === canonicalJson(given))
  return same ? undefined : at
}

function identical(written: unknown, given: unknown, grouped = true): boolean {
  if (!isObject(written) || !isObject(given)) {
    return false
  }
  const names = Object.keys(written)
  return (
    names.length === Object.keys(given).length &&
    names.every(name => {
      const value = written[name]
      const other = given[name]
      if (Array.isArray(value) && Array.isArray(other)) {
        const elements: unknown[] = other
        return (
          value.length === elements.length &&
          value.every((element, index) => element === elements[index])
        )
      }
      return (
        Object.hasOwn(given, name) &&
        (value === other || (grouped && identical(value, other, false)))
      )
    })
  )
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
