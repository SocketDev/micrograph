import { GraphTreeMeter, MicroSBOMSubjectIndex, storeSubjectGraph } from '../overlay/subject-index.js'
import { MicroSBOMRecordError } from '../store/store.js'

import type { MicroSBOMListFlags } from '../format/document.js'
import type { GraphOverlayNumbering, MicroSBOMLoadOptions, MicroSBOMOverlays } from '../overlay/overlay.js'
import type { MicroSBOMOverlayValues } from '../overlay/overlay-registry.js'

export type SBOMCompleteness = 'complete' | 'unknown' | 'incomplete'

/** One record of §7's flat SBOM: a package, or a member that is no package. */
export type SBOMRecord = {
  readonly node: number
  // Records, by node; undefined when no reading of it is resolved or lists any.
  readonly dependsOn: ReadonlySet<number> | undefined
  readonly completeness: SBOMCompleteness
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
  readonly index: MicroSBOMSubjectIndex
}

async function walksOf<P, Values>(
  overlays: MicroSBOMOverlays<P, Values>,
  { meter, treeBudget }: MicroSBOMLoadOptions,
): Promise<Walks> {
  const numbering = await overlays.store.documentNumbering()
  const used = meter ?? new GraphTreeMeter(treeBudget)
  return { meter: used, numbering, index: new MicroSBOMSubjectIndex(storeSubjectGraph(overlays.store, numbering), used) }
}

/** The projection of each workspace of `producer` (§7). */
export async function projectSBOMs<P, Values extends MicroSBOMOverlayValues>(
  overlays: MicroSBOMOverlays<P, Values>,
  producer: number,
  options: MicroSBOMLoadOptions = {},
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
export async function projectSBOM<P, Values extends MicroSBOMOverlayValues>(
  overlays: MicroSBOMOverlays<P, Values>,
  producer: number,
  workspace: number,
  options: MicroSBOMLoadOptions = {},
): Promise<SBOMProjection> {
  const producerNode = overlays.store.readStored(producer)
  if (producerNode.kind !== 'producer' || !producerNode.workspaces.includes(workspace)) {
    throw new Error(`[${producer}, ${workspace}] is not a workspace subject`)
  }
  return project(overlays, producer, workspace, await walksOf(overlays, options))
}

type Building = {
  dependsOn: Set<number> | undefined
  unresolved: boolean
  // The most records one incomplete reading lists; -1 for none.
  incomplete: number
  readonly files: Set<string>
}

// An incomplete reading has more than it lists, which may be what another
// lists; so the union surely has more only when that reading lists all of it.
function completenessOf({ dependsOn, unresolved, incomplete }: Building): SBOMCompleteness {
  if (!unresolved) {
    return 'complete'
  }
  return incomplete === (dependsOn?.size ?? 0) ? 'incomplete' : 'unknown'
}

async function project<P, Values extends MicroSBOMOverlayValues>(
  overlays: MicroSBOMOverlays<P, Values>,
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
      found = { dependsOn: undefined, unresolved: false, incomplete: -1, files: new Set() }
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
          throw new MicroSBOMRecordError('W3b', `A module dependency names member ${stored.member}, outside workspace ${workspace}`)
        }
      }
      recordOfDependency.set(dependency, record)
      building(record)
    }
    return record
  }
  const dependOn = (record: number, targets: readonly number[], flags: MicroSBOMListFlags) => {
    const into = building(record)
    if (!flags.unresolved || targets.length) {
      into.dependsOn ??= new Set()
      for (const target of targets) {
        into.dependsOn.add(recordOf(target))
      }
    }
    if (flags.unresolved) {
      into.unresolved = true
    }
    if (flags.incomplete) {
      into.incomplete = Math.max(into.incomplete, new Set(targets.map(recordOf)).size)
    }
  }

  const path = [numbering.position(producer), numbering.position(workspace)]
  const listed = new Map<number, readonly number[]>()
  for (const [member, { record, groups }] of members) {
    dependOn(record, [], {})
    for (const group of groups) {
      const groupNode = store.readStored(group)
      if (groupNode.kind !== 'dependencyGroup') {
        throw new Error(`Node ${group} is not a dependency group`)
      }
      const direct = groupNode.direct ?? []
      meter.charge(direct.length)
      dependOn(record, direct, groupNode)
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
      const record = recordOf(dependency)
      const stored = store.readStored(dependency)
      if (stored.kind === 'dependency') {
        dependOn(record, stored.dependsOn ?? [], stored)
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
    records: Array.from(records, ([node, found]) => ({
      node,
      dependsOn: found.dependsOn,
      completeness: completenessOf(found),
      files: found.files,
    })),
  }
}
