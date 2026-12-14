// Generated from facts-sbom-spec.json by `pnpm run generate`.

import type { GraphRecordReader } from '../graph/graph-records.js'

export type FactsSBOMKind =
  | 'producer'
  | 'workspace'
  | 'member'
  | 'dependencyGroup'
  | 'dependency'
  | 'replacement'
  | 'package'

export const FACTS_SBOM_KIND_NAMES: readonly FactsSBOMKind[] = [
  'producer',
  'workspace',
  'member',
  'dependencyGroup',
  'dependency',
  'replacement',
  'package',
]

export type FactsSBOMPackage = {
  i: string
}

export type FactsSBOMModuleDependency = {
  m: number
  d?: number[]
  u?: never
  i?: never
  p?: never
}

export type FactsSBOMPackageDependency = {
  p: number
  d?: number[]
  u?: never
  i?: never
  m?: never
}

export type FactsSBOMUnresolvedDependency = {
  p: number
  d?: number[]
  u: true
  i?: never
  m?: never
}

export type FactsSBOMIncompleteDependency = {
  p: number
  d?: number[]
  u: true
  i: true
  m?: never
}

export type FactsSBOMUnresolvedModuleDependency = {
  m: number
  d?: number[]
  u: true
  i?: never
  p?: never
}

export type FactsSBOMIncompleteModuleDependency = {
  m: number
  d?: number[]
  u: true
  i: true
  p?: never
}

export type FactsSBOMDependency =
  | FactsSBOMModuleDependency
  | FactsSBOMPackageDependency
  | FactsSBOMUnresolvedDependency
  | FactsSBOMIncompleteDependency
  | FactsSBOMUnresolvedModuleDependency
  | FactsSBOMIncompleteModuleDependency

export type FactsSBOMReplacement = {
  f: number
  t: number
}

export type FactsSBOMResolvedDependencyGroup = {
  n: string
  d?: number[]
  r?: number[]
  u?: never
  i?: never
}

export type FactsSBOMUnresolvedDependencyGroup = {
  n: string
  d?: number[]
  r?: number[]
  u: true
  i?: never
}

export type FactsSBOMIncompleteDependencyGroup = {
  n: string
  d?: number[]
  r?: number[]
  u: true
  i: true
}

export type FactsSBOMDependencyGroup =
  | FactsSBOMResolvedDependencyGroup
  | FactsSBOMUnresolvedDependencyGroup
  | FactsSBOMIncompleteDependencyGroup

export type FactsSBOMMember = {
  k: string
  p?: number
  d?: number[]
}

export type FactsSBOMWorkspace = {
  r: number
  m: number[]
  u?: number[]
}

export type FactsSBOMProducer = {
  t: string
  s?: string
  r?: string
  w: number[]
}

export type FactsSBOMNode =
  | FactsSBOMPackage
  | FactsSBOMDependency
  | FactsSBOMReplacement
  | FactsSBOMDependencyGroup
  | FactsSBOMMember
  | FactsSBOMWorkspace
  | FactsSBOMProducer

export type FactsSBOMDeclaration = {
  n: string
  s?: string
  r?: true
  h?: true
  v: unknown
  u?: number[]
}

export type FactsSBOMChunk = {
  n: string
  d?: number
  v: unknown
}

export type FactsSBOMOverlayRecord = {
  n: string
  d?: number
  s: number[]
  u: number
} & (
  | { v: unknown[] | number; c: string | number; l?: number[] | number }
  | { a: number[] | number; e: unknown[] | number }
  | { e: unknown[] | number }
  | { a: number[] | number; v: unknown[] | number; c: string | number }
)

export type FactsSBOM = {
  spec: 'facts-sbom'
  version: 1
  k?: FactsSBOMPackage[]
  d?: FactsSBOMDependency[]
  r?: FactsSBOMReplacement[]
  g?: FactsSBOMDependencyGroup[]
  m?: FactsSBOMMember[]
  w?: FactsSBOMWorkspace[]
  p?: FactsSBOMProducer[]
  e?: FactsSBOMDeclaration[]
  c?: FactsSBOMChunk[]
  o?: FactsSBOMOverlayRecord[]
}

export type FactsSBOMNodeInput<P> =
  | { kind: 'producer'; tool: string; source?: string; run?: string; workspaces: number[] }
  | { kind: 'workspace'; root: number; members: number[]; unreached?: number[] }
  | { kind: 'member'; key: string; package?: number; dependencyGroups?: number[] }
  | { kind: 'dependencyGroup'; name: string; direct?: number[]; replacements?: number[]; unresolved?: never; incomplete?: never }
  | { kind: 'dependencyGroup'; name: string; direct?: number[]; replacements?: number[]; unresolved: true; incomplete?: never }
  | { kind: 'dependencyGroup'; name: string; direct?: number[]; replacements?: number[]; unresolved: true; incomplete: true }
  | { kind: 'dependency'; member: number; dependsOn?: number[]; unresolved?: never; incomplete?: never; package?: never }
  | { kind: 'dependency'; package: number; dependsOn?: number[]; unresolved?: never; incomplete?: never; member?: never }
  | { kind: 'dependency'; package: number; dependsOn?: number[]; unresolved: true; incomplete?: never; member?: never }
  | { kind: 'dependency'; package: number; dependsOn?: number[]; unresolved: true; incomplete: true; member?: never }
  | { kind: 'dependency'; member: number; dependsOn?: number[]; unresolved: true; incomplete?: never; package?: never }
  | { kind: 'dependency'; member: number; dependsOn?: number[]; unresolved: true; incomplete: true; package?: never }
  | { kind: 'replacement'; from: number; to: number }
  | { kind: 'package'; id: P }

export type FactsSBOMSlotNames = {
  producer: 'workspaces'
  workspace: 'root' | 'members' | 'unreached'
  member: 'package' | 'dependencyGroups'
  dependencyGroup: 'direct' | 'replacements'
  dependency: 'package' | 'dependsOn'
  replacement: 'from' | 'to'
  package: never
}

export type FactsSBOMRoles = {
  producer: 'workspaces'
  workspace: 'root' | 'members' | 'unreached'
  member: 'package' | 'dependencyGroups'
  dependencyGroup: 'direct' | 'replacements'
  dependency: 'subject' | 'dependsOn'
  replacement: 'from' | 'to'
  package: never
}

export type FactsSBOMSubjectKind =
  | 'producer'
  | 'workspace'
  | 'member'
  | 'group'
  | 'use'
  | 'memberDependency'
  | 'package'
  | 'producerPackage'

export const FACTS_SBOM_SUBJECT_KINDS: readonly FactsSBOMSubjectKind[] = [
  'producer',
  'workspace',
  'member',
  'group',
  'use',
  'memberDependency',
  'package',
  'producerPackage',
]

export function factsSBOMNodeInputOf(
  read: GraphRecordReader,
): FactsSBOMNodeInput<string> {
  switch (read.kind) {
    case 'producer': {
      const string1 = read.optionalString(1)
      const string2 = read.optionalString(2)
      return {
        kind: 'producer',
        tool: read.string(0),
        ...(string1 === undefined ? {} : { source: string1 }),
        ...(string2 === undefined ? {} : { run: string2 }),
        workspaces: read.list(0),
      }
    }
    case 'workspace': {
      return {
        kind: 'workspace',
        root: read.one(0),
        members: read.list(1),
        unreached: read.list(2),
      }
    }
    case 'member': {
      const slot0 = read.optional(0)
      return {
        kind: 'member',
        key: read.string(0),
        ...(slot0 === undefined ? {} : { package: slot0 }),
        dependencyGroups: read.list(1),
      }
    }
    case 'dependencyGroup':
      switch (read.form) {
        case 'resolved': {
          return {
            kind: 'dependencyGroup',
            name: read.string(0),
            direct: read.list(0),
            replacements: read.list(1),
          }
        }
        case 'unresolved': {
          return {
            kind: 'dependencyGroup',
            name: read.string(0),
            direct: read.list(0),
            replacements: read.list(1),
            unresolved: true,
          }
        }
        case 'incomplete': {
          return {
            kind: 'dependencyGroup',
            name: read.string(0),
            direct: read.list(0),
            replacements: read.list(1),
            unresolved: true,
            incomplete: true,
          }
        }
      }
      break
    case 'dependency':
      switch (read.form) {
        case 'module': {
          return {
            kind: 'dependency',
            member: read.one(0),
            dependsOn: read.list(1),
          }
        }
        case 'package': {
          return {
            kind: 'dependency',
            package: read.one(0),
            dependsOn: read.list(1),
          }
        }
        case 'unresolved': {
          return {
            kind: 'dependency',
            package: read.one(0),
            dependsOn: read.list(1),
            unresolved: true,
          }
        }
        case 'incomplete': {
          return {
            kind: 'dependency',
            package: read.one(0),
            dependsOn: read.list(1),
            unresolved: true,
            incomplete: true,
          }
        }
        case 'unresolvedModule': {
          return {
            kind: 'dependency',
            member: read.one(0),
            dependsOn: read.list(1),
            unresolved: true,
          }
        }
        case 'incompleteModule': {
          return {
            kind: 'dependency',
            member: read.one(0),
            dependsOn: read.list(1),
            unresolved: true,
            incomplete: true,
          }
        }
      }
      break
    case 'replacement': {
      return {
        kind: 'replacement',
        from: read.one(0),
        to: read.one(1),
      }
    }
    case 'package': {
      return {
        kind: 'package',
        id: read.string(0),
      }
    }
  }
  throw new Error(`No FactsSBOM record of kind ${read.kind} and form ${read.form}`)
}

export function factsSBOMNodeWithHost<P, Q>(
  node: FactsSBOMNodeInput<P>,
  host: (value: P) => Q,
): FactsSBOMNodeInput<Q> {
  if (node.kind === 'package') {
    return {
      kind: 'package',
      id: host(node.id),
    }
  }
  return node
}
