import { compileGraphSpec, graphKindSlot } from '../graph/graph-spec.js'
import { MICRO_SBOM_KIND_NAMES } from './micro-sbom.generated.js'
import specJson from './micro-sbom-spec.json' with { type: 'json' }

import type { GraphRebinding, GraphSpec } from '../graph/graph-spec.js'
import type {
  MicroSBOMIncompleteModuleDependency,
  MicroSBOMKind,
  MicroSBOMModuleDependency,
  MicroSBOMNodeInput,
  MicroSBOMRoles,
  MicroSBOMSlotNames,
  MicroSBOMUnresolvedModuleDependency,
} from './micro-sbom.generated.js'

export type {
  MicroSBOM,
  MicroSBOMChunk,
  MicroSBOMDeclaration,
  MicroSBOMDependency,
  MicroSBOMDependencyGroup,
  MicroSBOMIncompleteDependency,
  MicroSBOMIncompleteDependencyGroup,
  MicroSBOMIncompleteModuleDependency,
  MicroSBOMKind,
  MicroSBOMMember,
  MicroSBOMModuleDependency,
  MicroSBOMNode,
  MicroSBOMOverlayRecord,
  MicroSBOMPackage,
  MicroSBOMPackageDependency,
  MicroSBOMProducer,
  MicroSBOMReplacement,
  MicroSBOMResolvedDependencyGroup,
  MicroSBOMRoles,
  MicroSBOMSlotNames,
  MicroSBOMUnresolvedDependency,
  MicroSBOMUnresolvedDependencyGroup,
  MicroSBOMUnresolvedModuleDependency,
  MicroSBOMWorkspace,
} from './micro-sbom.generated.js'

export type MicroSBOMMemberDependency =
  | MicroSBOMModuleDependency
  | MicroSBOMUnresolvedModuleDependency
  | MicroSBOMIncompleteModuleDependency

type GroupInput = Extract<MicroSBOMNodeInput<string>, { kind: 'dependencyGroup' }>

type ListFlagsOf<T extends GroupInput> = T extends unknown
  ? Pick<T, 'unresolved' | 'incomplete'>
  : never

export type MicroSBOMListFlags = ListFlagsOf<GroupInput>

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

export type MicroSBOMGraphSpec = GraphSpec & { readonly rebinding: GraphRebinding }

function composable(spec: GraphSpec): MicroSBOMGraphSpec {
  const { rebinding } = spec
  if (!rebinding) {
    throw new Error('The spec does not say how documents compose')
  }
  return { ...spec, rebinding }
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

function kindIndex(kind: MicroSBOMKind): number {
  const index = MICRO_SBOM_SPEC.kindIndex.get(kind)
  if (index === undefined) {
    throw new Error(`No MicroSBOM kind ${kind}`)
  }
  return index
}

// A dependency's lists are a package dependency's.
export function microSBOMSlot<Kind extends MicroSBOMKind>(
  kind: Kind,
  name: MicroSBOMSlotNames[Kind],
): number {
  const slot = MICRO_SBOM_SPEC.kinds[kindIndex(kind)]?.defaultForm.slots.findIndex(slot => slot.name === name) ?? -1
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

export function isMicroSBOMKind(type: unknown): type is MicroSBOMKind {
  return KIND_NAMES.some(kind => kind === type)
}

export function isPosition(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 0
}

export function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}
