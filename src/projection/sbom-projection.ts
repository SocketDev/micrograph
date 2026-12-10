import { GraphTreeMeter, RichSBOMSubjectIndex, storeSubjectGraph } from '../overlay/subject-index.js'
import { RichSBOMRecordError } from '../store/store.js'

import type { GraphOverlayNumbering, RichSBOMLoadOptions, RichSBOMOverlays } from '../overlay/overlay.js'
import type { RichSBOMOverlayValues } from '../overlay/overlay-registry.js'

/** One record of §7's flat SBOM: a package, or a member that is no package. */
export type SBOMRecord = {
  readonly node: number
  // Records, by node; undefined when no reading of it is resolved.
  readonly dependsOn: ReadonlySet<number> | undefined
  readonly unknown: boolean
  // `definedAt` of its member, `writtenAt` of its dependencies.
  readonly files: ReadonlySet<string>
}

export type SBOMProjection = {
  readonly producer: number
  readonly workspace: number
  // The root's first.
  readonly records: readonly SBOMRecord[]
}

type Walks = {
  readonly meter: GraphTreeMeter
  readonly numbering: GraphOverlayNumbering
  readonly index: RichSBOMSubjectIndex
}

async function walksOf<P, Values>(
  overlays: RichSBOMOverlays<P, Values>,
  { meter, treeBudget }: RichSBOMLoadOptions,
): Promise<Walks> {
  const numbering = await overlays.store.documentNumbering()
  const used = meter ?? new GraphTreeMeter(treeBudget)
  return { meter: used, numbering, index: new RichSBOMSubjectIndex(storeSubjectGraph(overlays.store, numbering), used) }
}

/** The projection of each workspace of `producer` (§7). */
export async function projectSBOMs<P, Values extends RichSBOMOverlayValues>(
  overlays: RichSBOMOverlays<P, Values>,
  producer: number,
  options: RichSBOMLoadOptions = {},
): Promise<SBOMProjection[]> {
  const producerNode = overlays.store.readStored(producer)
  if (producerNode.kind !== 'producer') {
    throw new Error(`Node ${producer} is not a producer`)
  }
  const walks = await walksOf(overlays, options)
  const projections: SBOMProjection[] = []
  for (const workspace of producerNode.workspaces) {
    projections.push(await project(overlays, producer, workspace, walks))
  }
  return projections
}

/** The projection of the workspace subject `[producer, workspace]` (§7). */
export async function projectSBOM<P, Values extends RichSBOMOverlayValues>(
  overlays: RichSBOMOverlays<P, Values>,
  producer: number,
  workspace: number,
  options: RichSBOMLoadOptions = {},
): Promise<SBOMProjection> {
  const producerNode = overlays.store.readStored(producer)
  if (producerNode.kind !== 'producer' || !producerNode.workspaces.includes(workspace)) {
    throw new Error(`[${producer}, ${workspace}] is not a workspace subject`)
  }
  return project(overlays, producer, workspace, await walksOf(overlays, options))
}

type Building = { dependsOn: Set<number> | undefined; unknown: boolean; readonly files: Set<string> }

async function project<P, Values extends RichSBOMOverlayValues>(
  overlays: RichSBOMOverlays<P, Values>,
  producer: number,
  workspace: number,
  { meter, numbering, index }: Walks,
): Promise<SBOMProjection> {
  const { store } = overlays
  const workspaceNode = store.readStored(workspace)
  if (workspaceNode.kind !== 'workspace') {
    throw new Error(`Node ${workspace} is not a workspace`)
  }
  const members = new Map<number, { record: number; groups: readonly number[] }>()
  for (const member of [workspaceNode.root, ...workspaceNode.members.filter(node => node !== workspaceNode.root)]) {
    const memberNode = store.readStored(member)
    if (memberNode.kind !== 'member') {
      throw new Error(`Node ${member} is not a member`)
    }
    members.set(member, { record: memberNode.package ?? member, groups: memberNode.dependencyGroups ?? [] })
  }

  const records = new Map<number, Building>()
  const building = (record: number) => {
    let found = records.get(record)
    if (!found) {
      found = { dependsOn: undefined, unknown: false, files: new Set() }
      records.set(record, found)
    }
    return found
  }
  const recordOfDependency = new Map<number, number>()
  const recordOf = (dependency: number) => {
    let record = recordOfDependency.get(dependency)
    if (record === undefined) {
      const stored = store.readStored(dependency)
      if (stored.kind !== 'dependency') {
        throw new Error(`Node ${dependency} is not a dependency`)
      }
      if (stored.member === undefined) {
        record = stored.package
      } else {
        record = members.get(stored.member)?.record
        if (record === undefined) {
          throw new RichSBOMRecordError('W3b', `A module dependency names member ${stored.member}, outside workspace ${workspace}`)
        }
      }
      recordOfDependency.set(dependency, record)
      building(record)
    }
    return record
  }
  const dependOn = (record: number, targets: readonly number[]) => {
    const into = building(record)
    into.dependsOn ??= new Set()
    for (const target of targets) {
      into.dependsOn.add(recordOf(target))
    }
  }

  const path = [numbering.position(producer), numbering.position(workspace)]
  const listed = new Map<number, readonly number[]>()
  for (const [member, { record, groups }] of members) {
    dependOn(record, [])
    for (const group of groups) {
      const groupNode = store.readStored(group)
      const direct = groupNode.kind === 'dependencyGroup' ? (groupNode.direct ?? []) : []
      meter.charge(direct.length)
      dependOn(record, direct)
    }
    listed.set(member, await index.listBelow('memberDependency', [...path, numbering.position(member)]))
  }
  const reached = new Set<number>()
  for (const list of new Set(listed.values())) {
    for (const position of list) {
      const dependency = numbering.node(position)
      if (reached.has(dependency)) {
        continue
      }
      reached.add(dependency)
      const stored = store.readStored(dependency)
      const record = recordOf(dependency)
      if (stored.kind === 'dependency' && stored.unresolved === true) {
        building(record).unknown = true
      } else if (stored.kind === 'dependency') {
        dependOn(record, stored.dependsOn ?? [])
      }
    }
  }

  for (const [member, { record }] of members) {
    for (const { file } of overlays.all('definedAt', [producer, workspace, member])) {
      building(record).files.add(file)
    }
  }
  if (overlays.size('writtenAt') > 0) {
    for (const [member, list] of listed) {
      meter.charge(list.length)
      const prefix = [...path, numbering.position(member)]
      for (const [dependency, locations] of await overlays.under('writtenAt', [producer, workspace, member])) {
        if (!index.childIndex('memberDependency', prefix).has(numbering.position(dependency))) {
          continue
        }
        const { files } = building(recordOf(dependency))
        for (const { file } of locations) {
          files.add(file)
        }
      }
    }
  }
  return {
    producer,
    workspace,
    records: Array.from(records, ([node, { dependsOn, unknown, files }]) => ({ node, dependsOn, unknown, files })),
  }
}
