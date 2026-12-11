import { compileGraphSpec, graphKindSlot } from '../graph/graph-spec.js'
import { MICRO_SBOM_KIND_NAMES } from './micro-sbom.generated.js'
import specJson from './micro-sbom-spec.json' with { type: 'json' }

import type {
  GraphForm,
  GraphNumbering,
  GraphReachedWithin,
  GraphRebinding,
  GraphSpec,
} from '../graph/graph-spec.js'
import type { GraphDeclarationRecord } from '../overlay/overlay-declarations.js'
import type { GraphWrittenForm } from '../overlay/overlay-forms.js'
import type {
  MicroSBOMDependencyGroup,
  MicroSBOMKind,
  MicroSBOMModuleDependency,
  MicroSBOMNode,
  MicroSBOMRoles,
  MicroSBOMSlotNames,
} from './micro-sbom.generated.js'

export type {
  MicroSBOMDependency,
  MicroSBOMDependencyGroup,
  MicroSBOMIncompleteDependency,
  MicroSBOMIncompleteDependencyGroup,
  MicroSBOMKind,
  MicroSBOMMember,
  MicroSBOMModuleDependency,
  MicroSBOMNode,
  MicroSBOMPackage,
  MicroSBOMPackageDependency,
  MicroSBOMProducer,
  MicroSBOMReplacement,
  MicroSBOMResolvedDependencyGroup,
  MicroSBOMRoles,
  MicroSBOMSlotNames,
  MicroSBOMUnresolvedDependency,
  MicroSBOMUnresolvedDependencyGroup,
  MicroSBOMWorkspace,
} from './micro-sbom.generated.js'

export type MicroSBOMMemberDependency = MicroSBOMModuleDependency

type ListFlagsOf<T extends MicroSBOMDependencyGroup> = T extends unknown
  ? Pick<T, 'unresolved' | 'incomplete'>
  : never

export type MicroSBOMListFlags = ListFlagsOf<MicroSBOMDependencyGroup>

export function microSBOMListFlags(flags: {
  readonly unresolved?: boolean
  readonly incomplete?: boolean
}): MicroSBOMListFlags {
  if (!flags.unresolved) {
    return {}
  }
  return flags.incomplete
    ? { unresolved: true, incomplete: true }
    : { unresolved: true }
}

export type MicroSBOMGraphSpec = GraphSpec & {
  readonly reachedWithin: GraphReachedWithin
  readonly numbering: GraphNumbering
  readonly rebinding: GraphRebinding
}

function composable(spec: GraphSpec): MicroSBOMGraphSpec {
  const { reachedWithin, numbering, rebinding } = spec
  if (!reachedWithin || !numbering || !rebinding) {
    throw new Error('The spec does not say how documents compose')
  }
  return { ...spec, reachedWithin, numbering, rebinding }
}

export const MICRO_SBOM_SPEC: MicroSBOMGraphSpec = composable(
  compileGraphSpec(specJson),
)

export const MICRO_SBOM_NAME = 'micro-sbom'
export const MICRO_SBOM_VERSION = 1

const KIND_NAMES = MICRO_SBOM_KIND_NAMES

function kindNamed(name: string): MicroSBOMKind {
  const kind = KIND_NAMES.find(known => known === name)
  if (kind === undefined) {
    throw new Error(`The spec has a kind ${name} the types do not name`)
  }
  return kind
}

if (
  MICRO_SBOM_SPEC.name !== MICRO_SBOM_NAME ||
  MICRO_SBOM_SPEC.version !== MICRO_SBOM_VERSION ||
  MICRO_SBOM_SPEC.kinds.length !== KIND_NAMES.length
) {
  throw new Error('The spec is not the one the types describe')
}

// §6's first round compares kinds in this order.
export const MICRO_SBOM_KINDS: readonly MicroSBOMKind[] =
  MICRO_SBOM_SPEC.kinds.map(kind => kindNamed(kind.name))

export const MICRO_SBOM_BLOCKS: readonly MicroSBOMKind[] =
  MICRO_SBOM_SPEC.blocks.map(kind => MICRO_SBOM_KINDS[kind] ?? kindNamed(''))

export type MicroSBOMArity = 'one' | 'optional' | 'ordered' | 'set'

export type MicroSBOMSlot = {
  readonly name: string
  readonly arity: MicroSBOMArity
  readonly target: MicroSBOMKind
}

function slotsOfForm(form: GraphForm): readonly MicroSBOMSlot[] {
  return form.slots.map(({ name, arity, target }) => ({
    name,
    arity,
    target: kindNamed(target),
  }))
}

const FORM_SLOTS: readonly (readonly (readonly MicroSBOMSlot[])[])[] =
  MICRO_SBOM_SPEC.kinds.map(kind => kind.forms.map(slotsOfForm))

function kindIndex(kind: MicroSBOMKind): number {
  const index = MICRO_SBOM_SPEC.kindIndex.get(kind)
  if (index === undefined) {
    throw new Error(`No MicroSBOM kind ${kind}`)
  }
  return index
}

const MODULE_FORM =
  MICRO_SBOM_SPEC.kinds[kindIndex('dependency')]?.forms.find(
    form => form.name === 'module',
  )?.index ?? -1

// A dependency's lists are a package dependency's.
export const MICRO_SBOM_SLOTS: {
  readonly [Kind in MicroSBOMKind]: readonly MicroSBOMSlot[]
} = {
  producer: defaultSlots('producer'),
  workspace: defaultSlots('workspace'),
  member: defaultSlots('member'),
  dependencyGroup: defaultSlots('dependencyGroup'),
  dependency: defaultSlots('dependency'),
  replacement: defaultSlots('replacement'),
  package: defaultSlots('package'),
}

function defaultSlots(kind: MicroSBOMKind): readonly MicroSBOMSlot[] {
  const found = MICRO_SBOM_SPEC.kinds[kindIndex(kind)]
  return found ? slotsOfForm(found.defaultForm) : []
}

export function microSBOMSlotsOfForm(
  kind: number,
  form: number,
): readonly MicroSBOMSlot[] {
  const slots = FORM_SLOTS[kind]?.[form]
  if (!slots) {
    throw new Error(`No form ${form} of kind ${kind}`)
  }
  return slots
}

export function microSBOMSlots(
  kind: MicroSBOMKind,
  module: boolean,
): readonly MicroSBOMSlot[] {
  return kind === 'dependency' && module
    ? microSBOMSlotsOfForm(kindIndex(kind), MODULE_FORM)
    : MICRO_SBOM_SLOTS[kind]
}

export function microSBOMSlot<Kind extends MicroSBOMKind>(
  kind: Kind,
  name: MicroSBOMSlotNames[Kind],
): number {
  const slot = MICRO_SBOM_SLOTS[kind].findIndex(slot => slot.name === name)
  if (slot < 0) {
    throw new Error(`${kind} has no ${name}`)
  }
  return slot
}

export function microSBOMRole<Kind extends MicroSBOMKind>(
  kind: Kind,
  role: MicroSBOMRoles[Kind],
): number {
  return graphKindSlot(MICRO_SBOM_SPEC, kind, role)
}

// The string identity fields, in §5's comparison order.
export const MICRO_SBOM_IDENTITY_FIELDS: {
  readonly [Kind in MicroSBOMKind]: readonly string[]
} = {
  producer: stringFields('producer'),
  workspace: stringFields('workspace'),
  member: stringFields('member'),
  dependencyGroup: stringFields('dependencyGroup'),
  dependency: stringFields('dependency'),
  replacement: stringFields('replacement'),
  package: stringFields('package'),
}

function stringFields(kind: MicroSBOMKind): readonly string[] {
  return (MICRO_SBOM_SPEC.kinds[kindIndex(kind)]?.strings ?? []).map(
    ({ name }) => name,
  )
}

export type MicroSBOMHeader = {
  type: 'header'
  spec: typeof MICRO_SBOM_NAME
  version: typeof MICRO_SBOM_VERSION
}

export type MicroSBOMDeclaration = {
  type: 'declaration'
} & GraphDeclarationRecord

export type MicroSBOMOverlayRecord = {
  type: 'overlay'
  name: string
  declaration?: number
  scope: number[]
  subjects: number
} & GraphWrittenForm

export type MicroSBOMOverlayChunk = {
  type: 'overlay'
  name: string
  declaration?: number
  value: unknown
}

export type MicroSBOMRecord =
  | MicroSBOMHeader
  | MicroSBOMNode
  | MicroSBOMDeclaration
  | MicroSBOMOverlayChunk
  | MicroSBOMOverlayRecord

export type MicroSBOM = MicroSBOMRecord[]

export const MICRO_SBOM_HEADER: MicroSBOMHeader = {
  type: 'header',
  spec: MICRO_SBOM_NAME,
  version: MICRO_SBOM_VERSION,
}

export function emptyMicroSBOM(): MicroSBOM {
  return [{ ...MICRO_SBOM_HEADER }]
}

export function isMicroSBOMKind(type: unknown): type is MicroSBOMKind {
  return KIND_NAMES.some(kind => kind === type)
}

export function isMicroSBOMOverlayChunk(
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
