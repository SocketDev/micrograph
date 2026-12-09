import { compileGraphSpec } from './graph-spec.js'
import specJson from './rich-sbom-spec.json' with { type: 'json' }

import type { GraphForm, GraphSpec } from './graph-spec.js'
import type { RichSBOMOverlayForm } from './overlay-forms.js'

export const RICH_SBOM_SPEC: GraphSpec = compileGraphSpec(specJson)

export const RICH_SBOM_FORMAT = 'rich-sbom'
export const RICH_SBOM_VERSION = 1

const KIND_NAMES = [
  'producer',
  'workspace',
  'member',
  'dependencyGroup',
  'dependency',
  'replacement',
  'package',
] as const

export type RichSBOMKind = (typeof KIND_NAMES)[number]

function kindNamed(name: string): RichSBOMKind {
  const kind = KIND_NAMES.find(known => known === name)
  if (kind === undefined) {
    throw new Error(`The spec has a kind ${name} the types do not name`)
  }
  return kind
}

if (
  RICH_SBOM_SPEC.format !== RICH_SBOM_FORMAT ||
  RICH_SBOM_SPEC.version !== RICH_SBOM_VERSION ||
  RICH_SBOM_SPEC.kinds.length !== KIND_NAMES.length
) {
  throw new Error('The spec is not the one the types describe')
}

// §6's first round compares kinds in this order.
export const RICH_SBOM_KINDS: readonly RichSBOMKind[] =
  RICH_SBOM_SPEC.kinds.map(kind => kindNamed(kind.name))

export const RICH_SBOM_BLOCKS: readonly RichSBOMKind[] =
  RICH_SBOM_SPEC.blocks.map(kind => RICH_SBOM_KINDS[kind] ?? kindNamed(''))

export type RichSBOMArity = 'one' | 'optional' | 'ordered' | 'set'

export type RichSBOMSlot = {
  readonly name: string
  readonly arity: RichSBOMArity
  readonly target: RichSBOMKind
}

function slotsOfForm(form: GraphForm): readonly RichSBOMSlot[] {
  return form.slots.map(({ name, arity, target }) => ({
    name,
    arity,
    target: kindNamed(target),
  }))
}

const FORM_SLOTS: readonly (readonly (readonly RichSBOMSlot[])[])[] =
  RICH_SBOM_SPEC.kinds.map(kind => kind.forms.map(slotsOfForm))

function kindIndex(kind: RichSBOMKind): number {
  const index = RICH_SBOM_SPEC.kindIndex.get(kind)
  if (index === undefined) {
    throw new Error(`No Rich SBOM kind ${kind}`)
  }
  return index
}

const MODULE_FORM =
  RICH_SBOM_SPEC.kinds[kindIndex('dependency')]?.forms.find(
    form => form.name === 'module',
  )?.index ?? -1

// A dependency's lists are a package dependency's.
export const RICH_SBOM_SLOTS: {
  readonly [Kind in RichSBOMKind]: readonly RichSBOMSlot[]
} = {
  producer: defaultSlots('producer'),
  workspace: defaultSlots('workspace'),
  member: defaultSlots('member'),
  dependencyGroup: defaultSlots('dependencyGroup'),
  dependency: defaultSlots('dependency'),
  replacement: defaultSlots('replacement'),
  package: defaultSlots('package'),
}

function defaultSlots(kind: RichSBOMKind): readonly RichSBOMSlot[] {
  const found = RICH_SBOM_SPEC.kinds[kindIndex(kind)]
  return found ? slotsOfForm(found.defaultForm) : []
}

export function richSBOMSlotsOfForm(
  kind: number,
  form: number,
): readonly RichSBOMSlot[] {
  const slots = FORM_SLOTS[kind]?.[form]
  if (!slots) {
    throw new Error(`No form ${form} of kind ${kind}`)
  }
  return slots
}

export function richSBOMSlots(
  kind: RichSBOMKind,
  module: boolean,
): readonly RichSBOMSlot[] {
  return kind === 'dependency' && module
    ? richSBOMSlotsOfForm(kindIndex(kind), MODULE_FORM)
    : RICH_SBOM_SLOTS[kind]
}

export function richSBOMSlot(kind: RichSBOMKind, name: string): number {
  const slot = RICH_SBOM_SLOTS[kind].findIndex(slot => slot.name === name)
  if (slot < 0) {
    throw new Error(`${kind} has no ${name}`)
  }
  return slot
}

// The string identity fields, in §5's comparison order.
export const RICH_SBOM_IDENTITY_FIELDS: {
  readonly [Kind in RichSBOMKind]: readonly string[]
} = {
  producer: stringFields('producer'),
  workspace: stringFields('workspace'),
  member: stringFields('member'),
  dependencyGroup: stringFields('dependencyGroup'),
  dependency: stringFields('dependency'),
  replacement: stringFields('replacement'),
  package: stringFields('package'),
}

function stringFields(kind: RichSBOMKind): readonly string[] {
  return (RICH_SBOM_SPEC.kinds[kindIndex(kind)]?.strings ?? []).map(
    ({ name }) => name,
  )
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
  RichSBOMHeader | RichSBOMNode | RichSBOMOverlayBody | RichSBOMOverlayRecord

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
  return KIND_NAMES.some(kind => kind === type)
}

export function isRichSBOMOverlayBody(
  record: Record<string, unknown>,
): boolean {
  return !('scope' in record)
}

export function isPosition(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 0
}

export function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}
