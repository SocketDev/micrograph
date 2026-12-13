// Generated from micro-sbom-spec.json by `pnpm run generate`.

import type { GraphRecordReader } from '../graph/graph-records.js'

export type MicroSBOMKind =
  | 'producer'
  | 'workspace'
  | 'member'
  | 'dependencyGroup'
  | 'dependency'
  | 'replacement'
  | 'package'

export const MICRO_SBOM_KIND_NAMES: readonly MicroSBOMKind[] = [
  'producer',
  'workspace',
  'member',
  'dependencyGroup',
  'dependency',
  'replacement',
  'package',
]

export type MicroSBOMPackage = {
  i: string
}

export type MicroSBOMModuleDependency = {
  m: number
  d?: number[]
  u?: never
  i?: never
  p?: never
}

export type MicroSBOMPackageDependency = {
  p: number
  d?: number[]
  u?: never
  i?: never
  m?: never
}

export type MicroSBOMUnresolvedDependency = {
  p: number
  d?: number[]
  u: true
  i?: never
  m?: never
}

export type MicroSBOMIncompleteDependency = {
  p: number
  d?: number[]
  u: true
  i: true
  m?: never
}

export type MicroSBOMUnresolvedModuleDependency = {
  m: number
  d?: number[]
  u: true
  i?: never
  p?: never
}

export type MicroSBOMIncompleteModuleDependency = {
  m: number
  d?: number[]
  u: true
  i: true
  p?: never
}

export type MicroSBOMDependency =
  | MicroSBOMModuleDependency
  | MicroSBOMPackageDependency
  | MicroSBOMUnresolvedDependency
  | MicroSBOMIncompleteDependency
  | MicroSBOMUnresolvedModuleDependency
  | MicroSBOMIncompleteModuleDependency

export type MicroSBOMReplacement = {
  f: number
  t: number
}

export type MicroSBOMResolvedDependencyGroup = {
  n: string
  d?: number[]
  r?: number[]
  u?: never
  i?: never
}

export type MicroSBOMUnresolvedDependencyGroup = {
  n: string
  d?: number[]
  r?: number[]
  u: true
  i?: never
}

export type MicroSBOMIncompleteDependencyGroup = {
  n: string
  d?: number[]
  r?: number[]
  u: true
  i: true
}

export type MicroSBOMDependencyGroup =
  | MicroSBOMResolvedDependencyGroup
  | MicroSBOMUnresolvedDependencyGroup
  | MicroSBOMIncompleteDependencyGroup

export type MicroSBOMMember = {
  k: string
  p?: number
  d?: number[]
}

export type MicroSBOMWorkspace = {
  r: number
  m: number[]
  u?: number[]
}

export type MicroSBOMProducer = {
  t: string
  s?: string
  r?: string
  w: number[]
}

export type MicroSBOMNode =
  | MicroSBOMPackage
  | MicroSBOMDependency
  | MicroSBOMReplacement
  | MicroSBOMDependencyGroup
  | MicroSBOMMember
  | MicroSBOMWorkspace
  | MicroSBOMProducer

export type MicroSBOMDeclaration = {
  n: string
  s?: string
  r?: true
  h?: true
  v: unknown
  u?: number[]
}

export type MicroSBOMChunk = {
  n: string
  d?: number
  v: unknown
}

export type MicroSBOMOverlayRecord = {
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

export type MicroSBOM = {
  spec: 'micro-sbom'
  version: 1
  k?: MicroSBOMPackage[]
  d?: MicroSBOMDependency[]
  r?: MicroSBOMReplacement[]
  g?: MicroSBOMDependencyGroup[]
  m?: MicroSBOMMember[]
  w?: MicroSBOMWorkspace[]
  p?: MicroSBOMProducer[]
  e?: MicroSBOMDeclaration[]
  c?: MicroSBOMChunk[]
  o?: MicroSBOMOverlayRecord[]
}

export type MicroSBOMNodeInput<P> =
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

export type MicroSBOMSlotNames = {
  producer: 'workspaces'
  workspace: 'root' | 'members' | 'unreached'
  member: 'package' | 'dependencyGroups'
  dependencyGroup: 'direct' | 'replacements'
  dependency: 'package' | 'dependsOn'
  replacement: 'from' | 'to'
  package: never
}

export type MicroSBOMRoles = {
  producer: 'workspaces'
  workspace: 'root' | 'members' | 'unreached'
  member: 'package' | 'dependencyGroups'
  dependencyGroup: 'direct' | 'replacements'
  dependency: 'subject' | 'dependsOn'
  replacement: 'from' | 'to'
  package: never
}

export type MicroSBOMSubjectKind =
  | 'producer'
  | 'workspace'
  | 'member'
  | 'group'
  | 'use'
  | 'memberDependency'
  | 'package'
  | 'producerPackage'

export const MICRO_SBOM_SUBJECT_KINDS: readonly MicroSBOMSubjectKind[] = [
  'producer',
  'workspace',
  'member',
  'group',
  'use',
  'memberDependency',
  'package',
  'producerPackage',
]

export function microSBOMNodeInputOf(
  read: GraphRecordReader,
): MicroSBOMNodeInput<string> {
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
  throw new Error(`No MicroSBOM record of kind ${read.kind} and form ${read.form}`)
}

export function microSBOMNodeWithHost<P, Q>(
  node: MicroSBOMNodeInput<P>,
  host: (value: P) => Q,
): MicroSBOMNodeInput<Q> {
  if (node.kind === 'package') {
    return {
      kind: 'package',
      id: host(node.id),
    }
  }
  return node
}
