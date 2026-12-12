import { engine } from '../engine/engine.js'
import { MICRO_SBOM_SPEC } from '../format/document.js'
import { LockfileWorkspace, lockfileGraph } from '../lockfile/lockfile-encoding.js'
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

export async function lockfileEncoding(flags: number, members: readonly LockfileMemberInput[]): Promise<LockfileEncodingJson> {
  const order: LockfileOrder = { flagBits: flags, compareLabels: (a, b) => a - b }
  const workspace = new LockfileWorkspace(order)
  const added = []
  for (const member of members) {
    added.push(await workspace.addMember(lockfileGraph(member.contents, member.children), member.groups, member.declarations, member.asked))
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

export async function lockfileFormProblems(document: unknown, declared: LockfileDeclared | undefined): Promise<LockfileFormProblem[]> {
  const { NativeSpec, extensionProblemsOf } = engine()
  const overlays = declared ? [{ name: declared.name, subject: declared.subject, paths: Int32Array.from(declared.paths.flat()) }] : []
  const problems = await extensionProblemsOf(new NativeSpec(MICRO_SBOM_SPEC.source), new TextEncoder().encode(JSON.stringify(document)), overlays)
  return problems.map(({ rule, block, at, detail }) => ({
    rule,
    ...(block === undefined ? {} : { block }),
    ...(at === undefined ? {} : { at }),
    detail,
  }))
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
