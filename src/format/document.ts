import { compileGraphSpec, graphKindSlot } from '../graph/graph-spec.js'
import { FACTS_SBOM_KIND_NAMES } from './facts-sbom.generated.js'
import specJson from './facts-sbom-spec.json' with { type: 'json' }

import type { GraphRebinding, GraphSpec } from '../graph/graph-spec.js'
import type {
  FactsSBOMIncompleteModuleDependency,
  FactsSBOMKind,
  FactsSBOMModuleDependency,
  FactsSBOMNodeInput,
  FactsSBOMRoles,
  FactsSBOMSlotNames,
  FactsSBOMUnresolvedModuleDependency,
} from './facts-sbom.generated.js'

export type {
  FactsSBOM,
  FactsSBOMChunk,
  FactsSBOMDeclaration,
  FactsSBOMDependency,
  FactsSBOMDependencyGroup,
  FactsSBOMIncompleteDependency,
  FactsSBOMIncompleteDependencyGroup,
  FactsSBOMIncompleteModuleDependency,
  FactsSBOMKind,
  FactsSBOMMember,
  FactsSBOMModuleDependency,
  FactsSBOMNode,
  FactsSBOMOverlayRecord,
  FactsSBOMPackage,
  FactsSBOMPackageDependency,
  FactsSBOMProducer,
  FactsSBOMReplacement,
  FactsSBOMResolvedDependencyGroup,
  FactsSBOMRoles,
  FactsSBOMSlotNames,
  FactsSBOMUnresolvedDependency,
  FactsSBOMUnresolvedDependencyGroup,
  FactsSBOMUnresolvedModuleDependency,
  FactsSBOMWorkspace,
} from './facts-sbom.generated.js'

export type FactsSBOMMemberDependency =
  | FactsSBOMModuleDependency
  | FactsSBOMUnresolvedModuleDependency
  | FactsSBOMIncompleteModuleDependency

type GroupInput = Extract<FactsSBOMNodeInput<string>, { kind: 'dependencyGroup' }>

type ListFlagsOf<T extends GroupInput> = T extends unknown
  ? Pick<T, 'unresolved' | 'incomplete'>
  : never

export type FactsSBOMListFlags = ListFlagsOf<GroupInput>

export function factsSBOMListFlags(flags: {
  readonly unresolved?: boolean
  readonly incomplete?: boolean
}): FactsSBOMListFlags {
  if (!flags.unresolved) {
    return {}
  }
  return flags.incomplete
    ? { unresolved: true, incomplete: true }
    : { unresolved: true }
}

export type FactsSBOMGraphSpec = GraphSpec & { readonly rebinding: GraphRebinding }

function composable(spec: GraphSpec): FactsSBOMGraphSpec {
  const { rebinding } = spec
  if (!rebinding) {
    throw new Error('The spec does not say how documents compose')
  }
  return { ...spec, rebinding }
}

export const FACTS_SBOM_SPEC: FactsSBOMGraphSpec = composable(
  compileGraphSpec(specJson),
)

export const FACTS_SBOM_NAME = 'facts-sbom'
export const FACTS_SBOM_VERSION = 1

const KIND_NAMES = FACTS_SBOM_KIND_NAMES

function kindNamed(name: string): FactsSBOMKind {
  const kind = KIND_NAMES.find(known => known === name)
  if (kind === undefined) {
    throw new Error(`The spec has a kind ${name} the types do not name`)
  }
  return kind
}

if (
  FACTS_SBOM_SPEC.name !== FACTS_SBOM_NAME ||
  FACTS_SBOM_SPEC.version !== FACTS_SBOM_VERSION ||
  FACTS_SBOM_SPEC.kinds.length !== KIND_NAMES.length
) {
  throw new Error('The spec is not the one the types describe')
}

// §6's first round compares kinds in this order.
export const FACTS_SBOM_KINDS: readonly FactsSBOMKind[] =
  FACTS_SBOM_SPEC.kinds.map(kind => kindNamed(kind.name))

function kindIndex(kind: FactsSBOMKind): number {
  const index = FACTS_SBOM_SPEC.kindIndex.get(kind)
  if (index === undefined) {
    throw new Error(`No FactsSBOM kind ${kind}`)
  }
  return index
}

// A dependency's lists are a package dependency's.
export function factsSBOMSlot<Kind extends FactsSBOMKind>(
  kind: Kind,
  name: FactsSBOMSlotNames[Kind],
): number {
  const slot = FACTS_SBOM_SPEC.kinds[kindIndex(kind)]?.defaultForm.slots.findIndex(slot => slot.name === name) ?? -1
  if (slot < 0) {
    throw new Error(`${kind} has no ${name}`)
  }
  return slot
}

export function factsSBOMRole<Kind extends FactsSBOMKind>(
  kind: Kind,
  role: FactsSBOMRoles[Kind],
): number {
  return graphKindSlot(FACTS_SBOM_SPEC, kind, role)
}

export function isFactsSBOMKind(type: unknown): type is FactsSBOMKind {
  return KIND_NAMES.some(kind => kind === type)
}

export function isPosition(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 0
}

export function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}
