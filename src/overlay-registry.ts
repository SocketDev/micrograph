import { RICH_SBOM_OVERLAY_SPECS } from './rich-sbom-overlays.generated.js'

import type { RichSBOMOverlayValues } from './rich-sbom-overlays.generated.js'
import type { RichSBOMSubjectKind } from './rich-sbom.generated.js'

export type {
  RichSBOMGeneratedBy,
  RichSBOMLocation,
  RichSBOMOverlayValues,
} from './rich-sbom-overlays.generated.js'
export type { RichSBOMSubjectKind } from './rich-sbom.generated.js'
export { RICH_SBOM_OVERLAY_SPECS }

export type GraphOverlaySpec<Value> = {
  readonly subject: RichSBOMSubjectKind
  readonly repeatable: boolean
  readonly isValue: (value: unknown) => value is Value
  // Absent, the positions' values must agree.
  readonly merge?: (values: readonly unknown[]) => Value | undefined
  readonly references?: string
  // False, writers leave the overlay's values out.
  readonly written?: boolean
}

export type GraphBodySpec<Value> = {
  readonly body: true
  readonly isValue: (value: unknown) => value is Value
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

export function graphReferencedSpec<Values>(
  registry: GraphOverlayRegistry<Values>,
  name: string,
  references: string,
): GraphBodySpec<unknown> {
  const spec = isGraphOverlayName(registry, references)
    ? registry[references]
    : undefined
  if (!spec || !isGraphBodySpec(spec)) {
    throw new Error(
      `Overlay ${name} references ${references}, which holds no bodies`,
    )
  }
  return spec
}

export function defineGraphOverlayRegistry<Values>(
  registry: GraphOverlayRegistry<Values>,
): GraphOverlayRegistry<Values> {
  for (const name of graphOverlayNames(registry)) {
    const spec = registry[name]
    if (!isGraphBodySpec(spec) && spec.references !== undefined) {
      graphReferencedSpec(registry, name, spec.references)
    }
  }
  return registry
}

export const RICH_SBOM_OVERLAYS: GraphOverlayRegistry<RichSBOMOverlayValues> =
  defineGraphOverlayRegistry(RICH_SBOM_OVERLAY_SPECS)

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
