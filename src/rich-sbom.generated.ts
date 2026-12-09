// Generated from rich-sbom-spec.json by `pnpm run generate`.

export type RichSBOMKind =
  | 'producer'
  | 'workspace'
  | 'member'
  | 'dependencyGroup'
  | 'dependency'
  | 'replacement'
  | 'package'

export const RICH_SBOM_KIND_NAMES: readonly RichSBOMKind[] = [
  'producer',
  'workspace',
  'member',
  'dependencyGroup',
  'dependency',
  'replacement',
  'package',
]

export type RichSBOMPackage = {
  type: 'package'
  id: string
}

export type RichSBOMModuleDependency = {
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
  | RichSBOMModuleDependency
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

export type RichSBOMNode =
  | RichSBOMPackage
  | RichSBOMDependency
  | RichSBOMReplacement
  | RichSBOMDependencyGroup
  | RichSBOMMember
  | RichSBOMWorkspace
  | RichSBOMProducer

export type RichSBOMNodeInput<P> =
  | { kind: 'producer'; tool: string; source?: string; workspaces: number[] }
  | { kind: 'workspace'; root: number; members: number[]; unreached?: number[] }
  | { kind: 'member'; key: string; package?: number; dependencyGroups?: number[] }
  | { kind: 'dependencyGroup'; name: string; direct?: number[]; replacements?: number[] }
  | { kind: 'dependency'; member: number; dependsOn?: number[]; unresolved?: never }
  | { kind: 'dependency'; package: number; dependsOn?: number[]; unresolved?: never }
  | { kind: 'dependency'; package: number; unresolved: true; dependsOn?: never }
  | { kind: 'replacement'; from: number; to: number }
  | { kind: 'package'; id: P }

export type RichSBOMSlotNames = {
  producer: 'workspaces'
  workspace: 'root' | 'members' | 'unreached'
  member: 'package' | 'dependencyGroups'
  dependencyGroup: 'direct' | 'replacements'
  dependency: 'package' | 'dependsOn'
  replacement: 'from' | 'to'
  package: never
}

export type RichSBOMRoles = {
  producer: 'workspaces'
  workspace: 'root' | 'members' | 'unreached'
  member: 'package' | 'dependencyGroups'
  dependencyGroup: 'direct' | 'replacements'
  dependency: 'subject' | 'dependsOn'
  replacement: 'from' | 'to'
  package: never
}

export type RichSBOMSubjectKind =
  | 'producer'
  | 'workspace'
  | 'member'
  | 'group'
  | 'use'
  | 'memberDependency'
  | 'package'
  | 'producerPackage'

export const RICH_SBOM_SUBJECT_KINDS: readonly RichSBOMSubjectKind[] = [
  'producer',
  'workspace',
  'member',
  'group',
  'use',
  'memberDependency',
  'package',
  'producerPackage',
]
