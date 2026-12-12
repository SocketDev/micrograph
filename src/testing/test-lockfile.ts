import { MICRO_SBOM_SPEC } from '../format/document.js'
import { bindGraphExtensions } from '../graph/graph-extensions.js'
import { graphCoreProblems, graphExtensionProblems } from '../graph/graph-validate.js'
import { LockfileWorkspace } from '../lockfile/lockfile-encoding.js'
import { LOCKFILE_FORM } from '../lockfile/lockfile-form.js'
import { field, positions, text } from './test-corpus.js'

import type { CorpusFrom } from './test-corpus.js'
import type { LockfileOrder } from '../lockfile/lockfile-encoding.js'

export type LockfileMemberInput = {
  readonly contents: readonly number[]
  readonly children: readonly (readonly number[])[]
  readonly groups: readonly (readonly number[])[]
  readonly declarations?: readonly number[]
  readonly asked?: readonly number[]
}

export type LockfileEncodingJson = {
  readonly members: { groups: number[]; declarations: number[][]; uses: number[][] }[]
  readonly contents: number[]
  readonly dependsOn: number[][]
  readonly dependencyOf: number[]
  readonly groups: { direct: number[]; replacements: [number, number][] }[]
  readonly unreached: number[]
}

/** An encoder case: contents are a label shifted left by `flags` bits, labels ordered as numbers. */
export type LockfileCase = {
  readonly name: string
  readonly from: CorpusFrom
  readonly flags: number
  readonly members: readonly LockfileMemberInput[]
  readonly expected: LockfileEncodingJson
}

export type LockfileDeclared = {
  readonly name: string
  readonly subject: string
  readonly paths: readonly (readonly number[])[]
}

export type LockfileFormProblem = {
  readonly rule: string
  readonly block?: string
  readonly at?: number
  readonly detail: string
}

export type LockfileFormCase = {
  readonly name: string
  readonly from: CorpusFrom
  readonly document: unknown
  readonly declared?: LockfileDeclared
  readonly expected: readonly LockfileFormProblem[]
}

function graphOf({ contents, children }: LockfileMemberInput) {
  const childStart = [0]
  for (const list of children) {
    childStart.push((childStart.at(-1) ?? 0) + list.length)
  }
  return {
    contents: Int32Array.from(contents),
    childStart: Int32Array.from(childStart),
    children: Int32Array.from(children.flat()),
  }
}

export async function lockfileEncoding(flags: number, members: readonly LockfileMemberInput[]): Promise<LockfileEncodingJson> {
  const order: LockfileOrder = {
    labelOf: content => content >> flags,
    compareLabels: (a, b) => a - b,
    compareContents: (a, b) => a - b,
  }
  const workspace = new LockfileWorkspace(order)
  const added = []
  for (const member of members) {
    added.push(await workspace.addMember(graphOf(member), member.groups, member.declarations, member.asked))
  }
  const encoding = await workspace.finish()
  return {
    members: added.map(({ groups, declarations, uses }) => ({ groups, declarations, uses })),
    contents: Array.from(encoding.contents),
    dependsOn: encoding.dependsOn.map(targets => Array.from(targets)),
    dependencyOf: Array.from(encoding.dependencyOf),
    groups: encoding.groups.map(({ direct, replacements }) => ({ direct, replacements })),
    unreached: encoding.unreached,
  }
}

const EXTENSIONS = bindGraphExtensions(MICRO_SBOM_SPEC, [LOCKFILE_FORM])

export async function lockfileFormProblems(document: unknown, declared: LockfileDeclared | undefined): Promise<LockfileFormProblem[]> {
  const { problems, graph } = await graphCoreProblems(MICRO_SBOM_SPEC, document)
  if (!graph) {
    return problems
  }
  return graphExtensionProblems(EXTENSIONS, graph, (name: string) => {
    if (declared?.name !== name) {
      return undefined
    }
    const subject = MICRO_SBOM_SPEC.subjects.get(declared.subject)
    return subject && { subject, paths: declared.paths }
  })
}

function lists(value: unknown): number[][] {
  if (!Array.isArray(value)) {
    throw new Error(`Not a list of lists: ${JSON.stringify(value)}`)
  }
  return value.map(positions)
}

function optionalPositions(value: unknown, name: string): number[] | undefined {
  const found = field(value, name)
  return found === undefined ? undefined : positions(found)
}

export function lockfileMembersOf(value: unknown): LockfileMemberInput[] {
  const members = field(value, 'members')
  if (!Array.isArray(members)) {
    throw new Error(`No members in ${JSON.stringify(value)}`)
  }
  return members.map(member => {
    const declarations = optionalPositions(member, 'declarations')
    const asked = optionalPositions(member, 'asked')
    return {
      contents: positions(field(member, 'contents')),
      children: lists(field(member, 'children')),
      groups: lists(field(member, 'groups')),
      ...(declarations && { declarations }),
      ...(asked && { asked }),
    }
  })
}

export function lockfileDeclaredOf(value: unknown): LockfileDeclared | undefined {
  const declared = field(value, 'declared')
  return declared === undefined
    ? undefined
    : { name: text(declared, 'name'), subject: text(declared, 'subject'), paths: lists(field(declared, 'paths')) }
}
