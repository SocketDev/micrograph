import { MICRO_SBOM_OVERLAY_SPECS } from './micro-sbom-overlays.generated.js'
import {
  graphAlternativeOf,
  graphMemberType,
  graphValueStructured,
  isGraphUnion,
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

export type GraphSharedSpec<Value> = {
  readonly shared: true
  readonly isValue: (value: unknown) => value is Value
  readonly value: GraphValueType
}

export type GraphOverlayDeclaration<Value> =
  GraphOverlaySpec<Value> | GraphSharedSpec<Value>

export type GraphOverlayRegistry<Values> = {
  readonly [Name in keyof Values]: GraphOverlayDeclaration<Values[Name]>
}

export function isGraphSharedSpec<Value>(
  spec: GraphOverlayDeclaration<Value>,
): spec is GraphSharedSpec<Value> {
  return 'shared' in spec
}

export function graphScopedSpec<Values, Name extends keyof Values & string>(
  registry: GraphOverlayRegistry<Values>,
  name: Name,
): GraphOverlaySpec<Values[Name]> {
  const spec = registry[name]
  if (isGraphSharedSpec(spec)) {
    throw new Error(`Overlay ${name} is a shared type, not an overlay of subjects`)
  }
  return spec
}

export function graphSharedSpecOf<Values>(
  registry: GraphOverlayRegistry<Values>,
  name: string,
): GraphSharedSpec<unknown> | undefined {
  const spec = isGraphOverlayName(registry, name) ? registry[name] : undefined
  return spec && isGraphSharedSpec(spec) ? spec : undefined
}

export function graphReferencedSpec<Values>(
  registry: GraphOverlayRegistry<Values>,
  name: string,
  references: string,
): GraphSharedSpec<unknown> {
  const spec = graphSharedSpecOf(registry, references)
  if (!spec) {
    throw new Error(
      `Overlay ${name} references ${references}, which is no shared type`,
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
    case 'union':
      for (const alternative of type.alternatives.values()) {
        graphSharedTypes(alternative, found)
      }
      break
    case 'object':
      for (const property of type.properties.values()) {
        graphSharedTypes(property, found)
      }
      break
  }
  return found
}

/** Whether every shared value in `value` is one its type's spec accepts. */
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
        graphSharedSpecOf(registry, type.name)?.isValue(value) === true &&
        graphSharedValuesAccepted(registry, type.value, value)
      )
    case 'ref':
      return graphSharedValuesAccepted(registry, type.value, value)
    case 'union': {
      const chosen = [...type.alternatives.values()][graphAlternativeOf(type, value)]
      return chosen !== undefined && graphSharedValuesAccepted(registry, chosen, value)
    }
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
 * Refuses a registry with a `/` in a name, a name that is not I-JSON, a
 * single-valued overlay whose value is a union, or a shared type it does not
 * register as that type.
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
    if (!isGraphSharedSpec(spec) && !spec.repeatable && isGraphUnion(spec.value)) {
      throw new Error(`Overlay ${name} has a union for its value, which no record of its own holds`)
    }
    for (const [shared, type] of graphSharedTypes(spec.value)) {
      if (!sameGraphValueType(graphReferencedSpec(registry, name, shared).value, type)) {
        throw new Error(`Overlay ${name} gives shared type ${shared} another type`)
      }
    }
  }
  return registry
}

export type MicroSBOMOverlaySpec<Value> = GraphOverlaySpec<Value> & {
  readonly subject: MicroSBOMSubjectKind
}

export type MicroSBOMSharedSpec<Value> = GraphSharedSpec<Value>

export type MicroSBOMSpec<Value> =
  | MicroSBOMOverlaySpec<Value>
  | MicroSBOMSharedSpec<Value>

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
  if (isGraphSharedSpec(spec)) {
    throw new Error(`Overlay ${name} is a shared type, not an overlay of subjects`)
  }
  return spec
}

export const isMicroSBOMSharedSpec: <Value>(
  spec: MicroSBOMSpec<Value>,
) => spec is MicroSBOMSharedSpec<Value> = isGraphSharedSpec

export const microSBOMReferencedSpec: <Values>(
  registry: MicroSBOMRegistry<Values>,
  name: string,
  references: string,
) => MicroSBOMSharedSpec<unknown> = graphReferencedSpec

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
