import { MICRO_SBOM_OVERLAY_SPECS } from './micro-sbom-overlays.generated.js'
import {
  graphMemberType,
  graphValueStructured,
  sameGraphValueType,
} from '../graph/graph-spec.js'
import { isObject } from '../format/document.js'
import { refuseNonIJsonString } from '../util/canonical-json.js'

import type { GraphValueType } from '../graph/graph-spec.js'
import type { MicroSBOMSubjectKind } from '../format/micro-sbom.generated.js'
import type { MicroSBOMOverlayValues } from './micro-sbom-overlays.generated.js'

export type {
  MicroSBOMGeneratedBy,
  MicroSBOMLocation,
  MicroSBOMOverlayValues,
} from './micro-sbom-overlays.generated.js'
export type { MicroSBOMSubjectKind } from '../format/micro-sbom.generated.js'
export { MICRO_SBOM_OVERLAY_SPECS }

export type GraphOverlaySpec<Value> = {
  readonly subject: string
  readonly repeatable: boolean
  readonly isValue: (value: unknown) => value is Value
  // Where a value holds lists and shared values (§8).
  readonly value: GraphValueType
  // Absent, the positions' values must agree.
  readonly merge?: (values: readonly unknown[]) => Value | undefined
  // False, writers leave the overlay's values out.
  readonly written?: boolean
}

export type GraphBodySpec<Value> = {
  readonly body: true
  readonly isValue: (value: unknown) => value is Value
  readonly value: GraphValueType
}

export type GraphOverlayDeclaration<Value> =
  GraphOverlaySpec<Value> | GraphBodySpec<Value>

export type GraphOverlayRegistry<Values> = {
  readonly [Name in keyof Values]: GraphOverlayDeclaration<Values[Name]>
}

export function isGraphBodySpec<Value>(
  spec: GraphOverlayDeclaration<Value>,
): spec is GraphBodySpec<Value> {
  return 'body' in spec
}

export function graphScopedSpec<Values, Name extends keyof Values & string>(
  registry: GraphOverlayRegistry<Values>,
  name: Name,
): GraphOverlaySpec<Values[Name]> {
  const spec = registry[name]
  if (isGraphBodySpec(spec)) {
    throw new Error(`Overlay ${name} holds bodies, not values of subjects`)
  }
  return spec
}

export function graphBodySpecOf<Values>(
  registry: GraphOverlayRegistry<Values>,
  name: string,
): GraphBodySpec<unknown> | undefined {
  const spec = isGraphOverlayName(registry, name) ? registry[name] : undefined
  return spec && isGraphBodySpec(spec) ? spec : undefined
}

export function graphReferencedSpec<Values>(
  registry: GraphOverlayRegistry<Values>,
  name: string,
  references: string,
): GraphBodySpec<unknown> {
  const spec = graphBodySpecOf(registry, references)
  if (!spec) {
    throw new Error(
      `Overlay ${name} references ${references}, which holds no bodies`,
    )
  }
  return spec
}

export function graphSharedTypes(
  type: GraphValueType,
  found: Map<string, GraphValueType> = new Map(),
): Map<string, GraphValueType> {
  switch (type.type) {
    case 'shared':
      if (!found.has(type.name)) {
        found.set(type.name, type.value)
        graphSharedTypes(type.value, found)
      }
      break
    case 'ref':
      graphSharedTypes(type.value, found)
      break
    case 'map':
      graphSharedTypes(type.values, found)
      break
    case 'list':
      graphSharedTypes(type.items, found)
      break
    case 'object':
      for (const property of type.properties.values()) {
        graphSharedTypes(property, found)
      }
      break
  }
  return found
}

/** Whether every shared value in `value` is one its body spec accepts. */
export function graphSharedValuesAccepted<Values>(
  registry: GraphOverlayRegistry<Values>,
  type: GraphValueType,
  value: unknown,
): boolean {
  if (!graphValueStructured(type)) {
    return true
  }
  switch (type.type) {
    case 'shared':
      return (
        graphBodySpecOf(registry, type.name)?.isValue(value) === true &&
        graphSharedValuesAccepted(registry, type.value, value)
      )
    case 'ref':
      return graphSharedValuesAccepted(registry, type.value, value)
    case 'list':
      return (
        Array.isArray(value) &&
        value.every((item: unknown) =>
          graphSharedValuesAccepted(registry, type.items, item),
        )
      )
    case 'map':
    case 'object':
      return (
        !isObject(value) ||
        Object.entries(value).every(([key, member]) => {
          const below = graphMemberType(type, key)
          return (
            !below ||
            member === undefined ||
            graphSharedValuesAccepted(registry, below.type, member)
          )
        })
      )
    default:
      return true
  }
}

/** A subject's value: a repeatable overlay's is the list of its values. */
export function graphSubjectValueType(
  spec: GraphOverlaySpec<unknown>,
): GraphValueType {
  return spec.repeatable ? { type: 'list', items: spec.value } : spec.value
}

/**
 * Refuses a registry with a `/` in a name, a name that is not I-JSON, or a
 * shared type it does not register as a body of that type.
 */
export function defineGraphOverlayRegistry<Values>(
  registry: GraphOverlayRegistry<Values>,
): GraphOverlayRegistry<Values> {
  for (const name of graphOverlayNames(registry)) {
    if (name.includes('/')) {
      throw new Error(`Overlay ${name} has a / in its name`)
    }
    refuseNonIJsonString(name)
    const spec = registry[name]
    for (const [body, type] of graphSharedTypes(spec.value)) {
      if (!sameGraphValueType(graphReferencedSpec(registry, name, body).value, type)) {
        throw new Error(`Overlay ${name} gives body ${body} another type`)
      }
    }
  }
  return registry
}

export type MicroSBOMOverlaySpec<Value> = GraphOverlaySpec<Value> & {
  readonly subject: MicroSBOMSubjectKind
}

export type MicroSBOMBodySpec<Value> = GraphBodySpec<Value>

export type MicroSBOMSpec<Value> =
  | MicroSBOMOverlaySpec<Value>
  | MicroSBOMBodySpec<Value>

export type MicroSBOMRegistry<Values> = {
  readonly [Name in keyof Values]: MicroSBOMSpec<Values[Name]>
}

export function defineMicroSBOMRegistry<Values>(
  registry: MicroSBOMRegistry<Values>,
): MicroSBOMRegistry<Values> {
  defineGraphOverlayRegistry(registry)
  return registry
}

export const MICRO_SBOM_OVERLAYS: MicroSBOMRegistry<MicroSBOMOverlayValues> =
  defineMicroSBOMRegistry(MICRO_SBOM_OVERLAY_SPECS)

export function microSBOMScopedSpec<Values, Name extends keyof Values & string>(
  registry: MicroSBOMRegistry<Values>,
  name: Name,
): MicroSBOMOverlaySpec<Values[Name]> {
  const spec = registry[name]
  if (isGraphBodySpec(spec)) {
    throw new Error(`Overlay ${name} holds bodies, not values of subjects`)
  }
  return spec
}

export const isMicroSBOMBodySpec: <Value>(
  spec: MicroSBOMSpec<Value>,
) => spec is MicroSBOMBodySpec<Value> = isGraphBodySpec

export const microSBOMReferencedSpec: <Values>(
  registry: MicroSBOMRegistry<Values>,
  name: string,
  references: string,
) => MicroSBOMBodySpec<unknown> = graphReferencedSpec

export type GraphOverlayName<Values> = keyof Values & string

export function isGraphOverlayName<Values>(
  registry: GraphOverlayRegistry<Values>,
  name: string,
): name is GraphOverlayName<Values> {
  return Object.hasOwn(registry, name)
}

export function graphOverlayNames<Values>(
  registry: GraphOverlayRegistry<Values>,
): GraphOverlayName<Values>[] {
  return Object.keys(registry)
    .filter(name => isGraphOverlayName(registry, name))
    .sort()
}

export type MicroSBOMOverlayName<Values> = GraphOverlayName<Values>

export const isMicroSBOMOverlayName: <Values>(
  registry: MicroSBOMRegistry<Values>,
  name: string,
) => name is MicroSBOMOverlayName<Values> = isGraphOverlayName

export const microSBOMOverlayNames: <Values>(
  registry: MicroSBOMRegistry<Values>,
) => MicroSBOMOverlayName<Values>[] = graphOverlayNames
