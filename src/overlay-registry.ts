import { isObject, isPosition } from './document.js'

export type RichSBOMSubjectKind =
  | 'producer'
  | 'workspace'
  | 'member'
  | 'group'
  | 'use'
  | 'memberDependency'
  | 'package'
  | 'producerPackage'

export type RichSBOMOverlaySpec<Value> = {
  readonly subject: RichSBOMSubjectKind
  readonly repeatable: boolean
  readonly isValue: (value: unknown) => value is Value
  // Absent, the positions' values must agree.
  readonly merge?: (values: readonly unknown[]) => Value | undefined
  readonly references?: string
}

export type RichSBOMBodySpec<Value> = {
  readonly body: true
  readonly isValue: (value: unknown) => value is Value
}

export type RichSBOMSpec<Value> =
  | RichSBOMOverlaySpec<Value>
  | RichSBOMBodySpec<Value>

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

export type RichSBOMGeneratedBy = { name: string; version?: string }

// `file` is relative to the producer's input.
export type RichSBOMLocation = { file: string; start?: number; end?: number }

export type RichSBOMOverlayValues = {
  producer: RichSBOMGeneratedBy
  environment: Readonly<Record<string, string>>
  definedAt: RichSBOMLocation
  declarations: RichSBOMLocation
  writtenAt: RichSBOMLocation
  missingMetadata: true
}

function isString(value: unknown): value is string {
  return typeof value === 'string'
}

function isOptional(value: unknown, is: (value: unknown) => boolean): boolean {
  return value === undefined || is(value)
}

function hasOnly(value: Record<string, unknown>, keys: readonly string[]) {
  return Object.keys(value).every(key => keys.includes(key))
}

function isGeneratedBy(value: unknown): value is RichSBOMGeneratedBy {
  return (
    isObject(value) &&
    hasOnly(value, ['name', 'version']) &&
    isString(value['name']) &&
    isOptional(value['version'], isString)
  )
}

function isTrue(value: unknown): value is true {
  return value === true
}

function isEnvironment(
  value: unknown,
): value is Readonly<Record<string, string>> {
  return isObject(value) && Object.values(value).every(isString)
}

function isLocation(value: unknown): value is RichSBOMLocation {
  return (
    isObject(value) &&
    hasOnly(value, ['file', 'start', 'end']) &&
    isString(value['file']) &&
    isOptional(value['start'], isPosition) &&
    isOptional(value['end'], isPosition)
  )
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
  defineRichSBOMRegistry({
  producer: {
    subject: 'producer',
    repeatable: false,
    isValue: isGeneratedBy,
  },
  environment: {
    subject: 'workspace',
    repeatable: false,
    isValue: isEnvironment,
  },
  definedAt: {
    subject: 'member',
    repeatable: true,
    isValue: isLocation,
  },
  declarations: {
    subject: 'memberDependency',
    repeatable: true,
    isValue: isLocation,
  },
  writtenAt: {
    subject: 'memberDependency',
    repeatable: true,
    isValue: isLocation,
  },
  missingMetadata: {
    subject: 'producerPackage',
    repeatable: false,
    isValue: isTrue,
  },
})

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
