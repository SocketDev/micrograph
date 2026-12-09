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

export type RichSBOMOverlaySpec<Value> = {
  readonly subject: RichSBOMSubjectKind
  readonly repeatable: boolean
  readonly isValue: (value: unknown) => value is Value
  // Absent, the positions' values must agree.
  readonly merge?: (values: readonly unknown[]) => Value | undefined
  readonly references?: string
  // False, writers leave the overlay's values out.
  readonly written?: boolean
}

export type RichSBOMBodySpec<Value> = {
  readonly body: true
  readonly isValue: (value: unknown) => value is Value
}

export type RichSBOMSpec<Value> =
  RichSBOMOverlaySpec<Value> | RichSBOMBodySpec<Value>

export type RichSBOMRegistry<Values> = {
  readonly [Name in keyof Values]: RichSBOMSpec<Values[Name]>
}

export function isRichSBOMBodySpec<Value>(
  spec: RichSBOMSpec<Value>,
): spec is RichSBOMBodySpec<Value> {
  return 'body' in spec
}

export function richSBOMScopedSpec<Values, Name extends keyof Values & string>(
  registry: RichSBOMRegistry<Values>,
  name: Name,
): RichSBOMOverlaySpec<Values[Name]> {
  const spec = registry[name]
  if (isRichSBOMBodySpec(spec)) {
    throw new Error(`Overlay ${name} holds bodies, not values of subjects`)
  }
  return spec
}

export function richSBOMReferencedSpec<Values>(
  registry: RichSBOMRegistry<Values>,
  name: string,
  references: string,
): RichSBOMBodySpec<unknown> {
  const spec = isRichSBOMOverlayName(registry, references)
    ? registry[references]
    : undefined
  if (!spec || !isRichSBOMBodySpec(spec)) {
    throw new Error(
      `Overlay ${name} references ${references}, which holds no bodies`,
    )
  }
  return spec
}

export function defineRichSBOMRegistry<Values>(
  registry: RichSBOMRegistry<Values>,
): RichSBOMRegistry<Values> {
  for (const name of richSBOMOverlayNames(registry)) {
    const spec = registry[name]
    if (!isRichSBOMBodySpec(spec) && spec.references !== undefined) {
      richSBOMReferencedSpec(registry, name, spec.references)
    }
  }
  return registry
}

export const RICH_SBOM_OVERLAYS: RichSBOMRegistry<RichSBOMOverlayValues> =
  defineRichSBOMRegistry(RICH_SBOM_OVERLAY_SPECS)

export type RichSBOMOverlayName<Values> = keyof Values & string

export function isRichSBOMOverlayName<Values>(
  registry: RichSBOMRegistry<Values>,
  name: string,
): name is RichSBOMOverlayName<Values> {
  return Object.hasOwn(registry, name)
}

export function richSBOMOverlayNames<Values>(
  registry: RichSBOMRegistry<Values>,
): RichSBOMOverlayName<Values>[] {
  return Object.keys(registry)
    .filter(name => isRichSBOMOverlayName(registry, name))
    .sort()
}
