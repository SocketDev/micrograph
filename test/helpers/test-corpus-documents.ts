import { LockfileWorkspace, lockfileGraph } from '../../src/lockfile/lockfile.js'
import { MicroSBOMOverlays } from '../../src/overlay/overlay.js'
import { MICRO_SBOM_SPEC, microSBOMListFlags } from '../../src/format/document.js'
import { MicroSBOMStore } from '../../src/store/store.js'
import { nodeListOf } from './test-record-list.js'
import { CORPUS_REGISTRIES } from './test-corpus.js'
import { exportedText } from './test-generated-values.js'
import { below, random } from './test-scenarios.js'
import { identity } from './test-utils.js'

import type { LockfileSubject } from '../../src/lockfile/lockfile.js'

type MemberPlan = {
  readonly subjects: readonly LockfileSubjectPlan[]
  readonly children: readonly (readonly number[])[]
  readonly groups: readonly (readonly number[])[]
  readonly declarations: readonly number[]
}

type ListFlagsPlan = { readonly unresolved?: true; readonly incomplete?: true }

type LockfileSubjectPlan = ({ readonly package: number } | { readonly member: number }) & ListFlagsPlan

// Members whose dependencies form random cyclic graphs through module dependencies on other
// members, each with up to three groups; `scale` multiplies members and dependencies.
function memberPlans(seed: number, scale: number): MemberPlan[] {
  const next = random(seed)
  const pick = (n: number) => below(next, n)
  const members = (3 + pick(3)) * scale
  return Array.from({ length: members }, () => {
    const size = (4 + pick(8)) * scale
    const flags = (roll: number): ListFlagsPlan => (roll === 0 ? { unresolved: true } : roll === 1 ? { unresolved: true, incomplete: true } : {})
    const subjects = Array.from({ length: size }, (): LockfileSubjectPlan => {
      const roll = pick(10)
      return roll < 2 ? { member: pick(members), ...flags(pick(5)) } : { package: pick(3), ...flags(roll - 2) }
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
  const declared: { workspace: number; member: number; key: string; dependency: number }[] = []
  const written: number[] = []
  for (const listed of workspaces) {
    const encoder = new LockfileWorkspace(store)
    const added = []
    for (const member of listed) {
      const plan = plans[member]
      const subjects = (plan?.subjects ?? []).map((subject): LockfileSubject =>
        'member' in subject
          ? { member: `m${subject.member}`, ...microSBOMListFlags(subject) }
          : { package: packageNode(refs[subject.package] ?? 0), ...microSBOMListFlags(subject) },
      )
      const groups = (plan?.groups ?? []).map((direct, index) => {
        const roll = below(next, 8)
        return {
          name: GROUP_NAMES[index] ?? `g${index}`,
          direct,
          ...microSBOMListFlags({ unresolved: roll <= 1, incomplete: roll === 1 }),
        }
      })
      added.push(
        await encoder.addMember(
          { key: `m${member}`, groups },
          lockfileGraph(subjects, plan?.children ?? []),
          plan?.declarations ?? [],
        ),
      )
    }
    const lockfile = await encoder.commit(`m${listed[0] ?? 0}`)
    for (const [at, member] of lockfile.members.entries()) {
      for (const ids of added[at]?.declarations ?? []) {
        for (const id of ids) {
          declared.push({ workspace: written.length, member, key: `m${listed[at] ?? 0}`, dependency: lockfile.dependency(id) })
        }
      }
    }
    written.push(lockfile.workspace)
  }
  const batch = store.batch()
  const producer = batch.add({ kind: 'producer', tool: 't', workspaces: written })
  const other = shared ? batch.add({ kind: 'producer', tool: 'u', workspaces: [written[0] ?? -1] }) : undefined
  const node = await batch.commit()
  const overlays = new MicroSBOMOverlays(store, CORPUS_REGISTRIES['micro-sbom'])
  for (const { workspace, member, key, dependency } of declared) {
    for (const holder of other === undefined || workspace > 0 ? [producer] : [producer, other]) {
      overlays.set(
        'declarations',
        [node(holder), written[workspace] ?? -1, member, dependency],
        { file: key },
      )
    }
  }
  const doc: unknown = JSON.parse(await exportedText(overlays, { encoding: 'micrograph' }))
  return { doc: nodeListOf(MICRO_SBOM_SPEC, doc), written: doc }
}
