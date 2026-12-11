import { compileGraphSpec, graphKindSlot } from '../graph/graph-spec.js'
import { RICH_SBOM_KIND_NAMES } from './rich-sbom.generated.js'
import specJson from './rich-sbom-spec.json' with { type: 'json' }

import type {
  GraphForm,
  GraphNumbering,
  GraphReachedWithin,
  GraphRebinding,
  GraphSpec,
} from '../graph/graph-spec.js'
import type { GraphWrittenForm } from '../overlay/overlay-forms.js'
import type {
  RichSBOMDependencyGroup,
  RichSBOMKind,
  RichSBOMModuleDependency,
  RichSBOMNode,
  RichSBOMRoles,
  RichSBOMSlotNames,
} from './rich-sbom.generated.js'

export type {
  RichSBOMDependency,
  RichSBOMDependencyGroup,
  RichSBOMIncompleteDependency,
  RichSBOMIncompleteDependencyGroup,
  RichSBOMKind,
  RichSBOMMember,
  RichSBOMModuleDependency,
  RichSBOMNode,
  RichSBOMPackage,
  RichSBOMPackageDependency,
  RichSBOMProducer,
  RichSBOMReplacement,
  RichSBOMResolvedDependencyGroup,
  RichSBOMRoles,
  RichSBOMSlotNames,
  RichSBOMUnresolvedDependency,
  RichSBOMUnresolvedDependencyGroup,
  RichSBOMWorkspace,
} from './rich-sbom.generated.js'

export type RichSBOMMemberDependency = RichSBOMModuleDependency

type ListFlagsOf<T extends RichSBOMDependencyGroup> = T extends unknown
  ? Pick<T, 'unresolved' | 'incomplete'>
  : never

export type RichSBOMListFlags = ListFlagsOf<RichSBOMDependencyGroup>

export function richSBOMListFlags(flags: {
  readonly unresolved?: boolean
  readonly incomplete?: boolean
}): RichSBOMListFlags {
  if (!flags.unresolved) {
    return {}
  }
  return flags.incomplete
    ? { unresolved: true, incomplete: true }
    : { unresolved: true }
}

export type RichSBOMGraphSpec = GraphSpec & {
  readonly reachedWithin: GraphReachedWithin
  readonly numbering: GraphNumbering
  readonly rebinding: GraphRebinding
}

function composable(spec: GraphSpec): RichSBOMGraphSpec {
  const { reachedWithin, numbering, rebinding } = spec
  if (!reachedWithin || !numbering || !rebinding) {
    throw new Error('The spec does not say how documents compose')
  }
  return { ...spec, reachedWithin, numbering, rebinding }
}

export const RICH_SBOM_SPEC: RichSBOMGraphSpec = composable(
  compileGraphSpec(specJson),
)

export const RICH_SBOM_NAME = 'rich-sbom'
export const RICH_SBOM_VERSION = 1

const KIND_NAMES = RICH_SBOM_KIND_NAMES

function kindNamed(name: string): RichSBOMKind {
  const kind = KIND_NAMES.find(known => known === name)
  if (kind === undefined) {
    throw new Error(`The spec has a kind ${name} the types do not name`)
  }
  return kind
}

if (
  RICH_SBOM_SPEC.name !== RICH_SBOM_NAME ||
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

export function richSBOMSlot<Kind extends RichSBOMKind>(
  kind: Kind,
  name: RichSBOMSlotNames[Kind],
): number {
  const slot = RICH_SBOM_SLOTS[kind].findIndex(slot => slot.name === name)
  if (slot < 0) {
    throw new Error(`${kind} has no ${name}`)
  }
  return slot
}

export function richSBOMRole<Kind extends RichSBOMKind>(
  kind: Kind,
  role: RichSBOMRoles[Kind],
): number {
  return graphKindSlot(RICH_SBOM_SPEC, kind, role)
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
  spec: typeof RICH_SBOM_NAME
  version: typeof RICH_SBOM_VERSION
}

export type RichSBOMOverlayRecord = {
  type: 'overlay'
  name: string
  scope: number[]
  subjects: number
} & GraphWrittenForm

export type RichSBOMOverlayBody = {
  type: 'overlay'
  name: string
  value: unknown
}

export type RichSBOMRecord =
  RichSBOMHeader | RichSBOMNode | RichSBOMOverlayBody | RichSBOMOverlayRecord

export type RichSBOM = RichSBOMRecord[]

export const RICH_SBOM_HEADER: RichSBOMHeader = {
  type: 'header',
  spec: RICH_SBOM_NAME,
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
