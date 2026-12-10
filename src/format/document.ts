import type { RichSBOMOverlayForm } from '../overlay/overlay-forms.js'

export const RICH_SBOM_FORMAT = 'rich-sbom'
export const RICH_SBOM_VERSION = 1

// §6's first round compares kinds in this order.
export const RICH_SBOM_KINDS = [
  'producer',
  'workspace',
  'member',
  'dependencyGroup',
  'dependency',
  'replacement',
  'package',
] as const

export type RichSBOMKind = (typeof RICH_SBOM_KINDS)[number]

export const RICH_SBOM_BLOCKS = [
  'package',
  'dependency',
  'replacement',
  'dependencyGroup',
  'member',
  'workspace',
  'producer',
] as const satisfies readonly RichSBOMKind[]

export type RichSBOMArity = 'one' | 'optional' | 'ordered' | 'set'

export type RichSBOMSlot = {
  readonly name: string
  readonly arity: RichSBOMArity
  readonly target: RichSBOMKind
}

const DEPENDS_ON: RichSBOMSlot = {
  name: 'dependsOn',
  arity: 'set',
  target: 'dependency',
}

// A dependency's lists are a package dependency's.
export const RICH_SBOM_SLOTS: {
  readonly [Kind in RichSBOMKind]: readonly RichSBOMSlot[]
} = {
  producer: [{ name: 'workspaces', arity: 'set', target: 'workspace' }],
  workspace: [
    { name: 'root', arity: 'one', target: 'member' },
    { name: 'members', arity: 'ordered', target: 'member' },
    { name: 'unreached', arity: 'set', target: 'dependency' },
  ],
  member: [
    { name: 'package', arity: 'optional', target: 'package' },
    { name: 'dependencyGroups', arity: 'ordered', target: 'dependencyGroup' },
  ],
  dependencyGroup: [
    { name: 'direct', arity: 'ordered', target: 'dependency' },
    { name: 'replacements', arity: 'set', target: 'replacement' },
  ],
  dependency: [
    { name: 'package', arity: 'one', target: 'package' },
    DEPENDS_ON,
  ],
  replacement: [
    { name: 'from', arity: 'one', target: 'dependency' },
    { name: 'to', arity: 'one', target: 'dependency' },
  ],
  package: [],
}

const MODULE_DEPENDENCY_SLOTS: readonly RichSBOMSlot[] = [
  { name: 'member', arity: 'one', target: 'member' },
  DEPENDS_ON,
]

export function richSBOMSlots(
  kind: RichSBOMKind,
  module: boolean,
): readonly RichSBOMSlot[] {
  return kind === 'dependency' && module
    ? MODULE_DEPENDENCY_SLOTS
    : RICH_SBOM_SLOTS[kind]
}

export function richSBOMSlot(kind: RichSBOMKind, name: string): number {
  const slot = RICH_SBOM_SLOTS[kind].findIndex(slot => slot.name === name)
  if (slot < 0) {
    throw new Error(`${kind} has no ${name}`)
  }
  return slot
}

// The string identity fields, in §5's comparison order. A dependency's
// `unresolved` is its form, not a string.
export const RICH_SBOM_IDENTITY_FIELDS: {
  readonly [Kind in RichSBOMKind]: readonly string[]
} = {
  producer: ['tool', 'source'],
  workspace: [],
  member: ['key'],
  dependencyGroup: ['name'],
  dependency: [],
  replacement: [],
  package: ['id'],
}

export type RichSBOMHeader = {
  type: 'header'
  format: typeof RICH_SBOM_FORMAT
  version: typeof RICH_SBOM_VERSION
}

export type RichSBOMPackage = {
  type: 'package'
  id: string
}

export type RichSBOMMemberDependency = {
  type: 'dependency'
  member: number
  dependsOn?: number[]
  unresolved?: never
}

export type RichSBOMPackageDependency = {
  type: 'dependency'
  package: number
  dependsOn?: number[]
  unresolved?: never
}

export type RichSBOMUnresolvedDependency = {
  type: 'dependency'
  package: number
  unresolved: true
  dependsOn?: never
}

export type RichSBOMDependency =
  | RichSBOMMemberDependency
  | RichSBOMPackageDependency
  | RichSBOMUnresolvedDependency

export type RichSBOMReplacement = {
  type: 'replacement'
  from: number
  to: number
}

export type RichSBOMDependencyGroup = {
  type: 'dependencyGroup'
  name: string
  direct?: number[]
  replacements?: number[]
}

export type RichSBOMMember = {
  type: 'member'
  key: string
  package?: number
  dependencyGroups?: number[]
}

export type RichSBOMWorkspace = {
  type: 'workspace'
  root: number
  members: number[]
  unreached?: number[]
}

export type RichSBOMProducer = {
  type: 'producer'
  tool: string
  source?: string
  workspaces: number[]
}

export type RichSBOMOverlayRecord = {
  type: 'overlay'
  name: string
  scope: number[]
  subjects: number
} & RichSBOMOverlayForm

export type RichSBOMOverlayBody = {
  type: 'overlay'
  name: string
  value: unknown
}

export type RichSBOMNode =
  | RichSBOMPackage
  | RichSBOMDependency
  | RichSBOMReplacement
  | RichSBOMDependencyGroup
  | RichSBOMMember
  | RichSBOMWorkspace
  | RichSBOMProducer

export type RichSBOMRecord =
  | RichSBOMHeader
  | RichSBOMNode
  | RichSBOMOverlayBody
  | RichSBOMOverlayRecord

export type RichSBOM = RichSBOMRecord[]

export const RICH_SBOM_HEADER: RichSBOMHeader = {
  type: 'header',
  format: RICH_SBOM_FORMAT,
  version: RICH_SBOM_VERSION,
}

export function emptyRichSBOM(): RichSBOM {
  return [{ ...RICH_SBOM_HEADER }]
}

export function isRichSBOMKind(type: unknown): type is RichSBOMKind {
  return RICH_SBOM_KINDS.some(kind => kind === type)
}

export function isRichSBOMOverlayBody(record: Record<string, unknown>): boolean {
  return !('scope' in record)
}

export function isPosition(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 0
}

export function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}
