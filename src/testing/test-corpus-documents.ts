import { LockfileContents, defineLockfile } from '../lockfile/lockfile.js'
import { LockfileWorkspace, lockfileGraph } from '../lockfile/lockfile-encoding.js'
import { MicroSBOMOverlays } from '../overlay/overlay.js'
import { MICRO_SBOM_SPEC } from '../format/document.js'
import { MicroSBOMStore } from '../store/store.js'
import { nodeListOf } from './test-record-list.js'
import { CORPUS_REGISTRIES } from './test-corpus.js'
import { exportedText } from './test-generated-values.js'
import { below, random } from './test-scenarios.js'
import { identity, storedPackageId } from './test-utils.js'

import type { LockfileSubject } from '../lockfile/lockfile.js'

type MemberPlan = {
  readonly subjects: readonly LockfileSubjectPlan[]
  readonly children: readonly (readonly number[])[]
  readonly groups: readonly (readonly number[])[]
  readonly declarations: readonly number[]
}

type LockfileSubjectPlan = { readonly package: number; readonly unresolved?: true; readonly incomplete?: true } | { readonly member: number }

// Members whose dependencies form random cyclic graphs that cross into other members, each with
// up to three groups; `scale` multiplies members and dependencies.
function memberPlans(seed: number, scale: number): MemberPlan[] {
  const next = random(seed)
  const pick = (n: number) => below(next, n)
  const members = (3 + pick(3)) * scale
  return Array.from({ length: members }, () => {
    const size = (4 + pick(8)) * scale
    const subjects = Array.from({ length: size }, (): LockfileSubjectPlan => {
      const roll = pick(10)
      return roll < 2
        ? { member: pick(members) }
        : { package: pick(3), ...(roll === 2 ? { unresolved: true } : roll === 3 ? { unresolved: true, incomplete: true } : {}) }
    })
    return {
      subjects,
      children: subjects.map(() => Array.from({ length: pick(3) }, () => pick(size))),
      groups: Array.from({ length: 1 + pick(3) }, () => Array.from({ length: 1 + pick(3) }, () => pick(size))),
      declarations: pick(2) ? [pick(size)] : [],
    }
  })
}

const GROUP_NAMES = ['main', 'test', 'build']

// Recorded through the lockfile encoder, RS §4's precondition for W13; `shared` adds a second workspace
// and a second producer that shares the first.
/** A lockfile's micrograph as written, and its node records as a record list. */
export async function lockfileDocument(
  seed: number,
  scale: number,
  shared: boolean,
): Promise<{ doc: unknown[]; written: unknown }> {
  const plans = memberPlans(seed, scale)
  const next = random(seed + 1000)
  const store = new MicroSBOMStore(identity)
  const packages = store.batch()
  const refs = [0, 1, 2].map(at => packages.add({ kind: 'package', id: `p${at}@1` }))
  const packageNode = await packages.commit()
  const contents = new LockfileContents(storedPackageId(store))
  const batch = store.batch()
  const reach = (from: readonly number[]) => {
    const found = new Set(from)
    for (const member of found) {
      for (const subject of plans[member]?.subjects ?? []) {
        if ('member' in subject) {
          found.add(subject.member)
        }
      }
    }
    return [...found].sort((a, b) => a - b)
  }
  const everyMember = plans.map((_, at) => at)
  const workspaces = shared ? [everyMember, reach(everyMember.filter(at => at % 2 === 0))] : [everyMember]
  const declared: { workspace: number; member: number; dependency: number }[] = []
  const written: number[] = []
  for (const listed of workspaces) {
    const encoder = new LockfileWorkspace(contents)
    const added = []
    for (const member of listed) {
      const plan = plans[member]
      const subjects = (plan?.subjects ?? []).map((subject): LockfileSubject =>
        'member' in subject
          ? { member: `m${subject.member}` }
          : { ...subject, package: packageNode(refs[subject.package] ?? 0) },
      )
      added.push(
        await encoder.addMember(
          await lockfileGraph(
            subjects.map(subject => contents.content(subject)),
            plan?.children ?? [],
          ),
          plan?.groups ?? [],
          plan?.declarations ?? [],
        ),
      )
    }
    const encoding = await encoder.finish()
    const members = listed.map(() => batch.reserve())
    const lockfile = defineLockfile(batch, contents, encoding, key => members[listed.indexOf(Number(key.slice(1)))] ?? -1)
    for (const [at, member] of members.entries()) {
      const groups = (added[at]?.groups ?? []).map((id, index) => {
        const roll = below(next, 8)
        return batch.add({
          kind: 'dependencyGroup',
          name: GROUP_NAMES[index] ?? `g${index}`,
          ...(lockfile.groups[id] ?? { direct: [], replacements: [] }),
          ...(roll === 0 ? { unresolved: true } : roll === 1 ? { unresolved: true, incomplete: true } : {}),
        })
      })
      batch.define(member, { kind: 'member', key: `m${listed[at] ?? 0}`, dependencyGroups: groups })
      for (const ids of added[at]?.declarations ?? []) {
        for (const id of ids) {
          declared.push({ workspace: written.length, member, dependency: lockfile.dependency(encoding.dependencyOf[id] ?? -1) })
        }
      }
    }
    written.push(batch.add({ kind: 'workspace', root: members[0] ?? -1, members, unreached: lockfile.unreached }))
  }
  const producer = batch.add({ kind: 'producer', tool: 't', workspaces: written })
  const other = shared ? batch.add({ kind: 'producer', tool: 'u', workspaces: [written[0] ?? -1] }) : undefined
  const node = await batch.commit()
  const overlays = new MicroSBOMOverlays(store, CORPUS_REGISTRIES['micro-sbom'])
  for (const { workspace, member, dependency } of declared) {
    for (const holder of other === undefined || workspace > 0 ? [producer] : [producer, other]) {
      overlays.set(
        'declarations',
        [node(holder), node(written[workspace] ?? -1), node(member), node(dependency)],
        { file: `m${member}` },
      )
    }
  }
  const doc: unknown = JSON.parse(await exportedText(overlays, { encoding: 'micrograph' }))
  return { doc: nodeListOf(MICRO_SBOM_SPEC, doc), written: doc }
}
