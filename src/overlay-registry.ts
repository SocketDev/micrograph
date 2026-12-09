import { isObject } from './document.js'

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
}

export type RichSBOMRegistry<Values> = {
  readonly [Name in keyof Values]: RichSBOMOverlaySpec<Values[Name]>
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

function isEnvironment(
  value: unknown,
): value is Readonly<Record<string, string>> {
  return isObject(value) && Object.values(value).every(isString)
}

function isOffset(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 0
}

function isLocation(value: unknown): value is RichSBOMLocation {
  return (
    isObject(value) &&
    hasOnly(value, ['file', 'start', 'end']) &&
    isString(value['file']) &&
    isOptional(value['start'], isOffset) &&
    isOptional(value['end'], isOffset)
  )
}

export const RICH_SBOM_OVERLAYS: RichSBOMRegistry<RichSBOMOverlayValues> = {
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
}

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
