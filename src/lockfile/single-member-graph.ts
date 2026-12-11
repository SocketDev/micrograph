import { microSBOMListFlags } from '../format/document.js'
import { compareCodeUnits } from '../util/canonical-json.js'
import { LockfileWorkspace, lockfileGraph } from './lockfile-encoding.js'
import { LockfileContents, defineLockfile } from './lockfile.js'

import type { MicroSBOMListFlags } from '../format/document.js'
import type { MicroSBOMStore } from '../store/store.js'

export type SingleMemberDependencies = {
  readonly dependsOn: readonly string[]
} & MicroSBOMListFlags

export type SingleMemberDocument = {
  readonly tool: string
  readonly source: string | undefined
  readonly run: string
  readonly group: string
  readonly root: string
  readonly refs: readonly string[]
  readonly idOf: (ref: string) => string
  readonly dependencies: (ref: string) => SingleMemberDependencies
}

export type SingleMemberOverlays = {
  readonly store: MicroSBOMStore<string>
  atomically(write: () => undefined): void
}

/**
 * Adds the document as one producer, and the values `state` states of its
 * nodes, in one write.
 */
export async function addSingleMemberProducer(
  overlays: SingleMemberOverlays,
  doc: SingleMemberDocument,
  state: (producer: number, packageAt: (ref: string) => number) => undefined,
): Promise<number> {
  const batch = overlays.store.batch()
  const ids: string[] = []
  const byId = new Map<string, number>()
  const packageOf = new Map<string, number>()
  for (const ref of doc.refs) {
    const id = doc.idOf(ref)
    let pkg = byId.get(id)
    if (pkg === undefined) {
      pkg = batch.add({ kind: 'package', id })
      byId.set(id, pkg)
      ids[~pkg] = id
    }
    packageOf.set(ref, pkg)
  }
  const packageAt = (ref: string) => {
    const pkg = packageOf.get(ref)
    if (pkg === undefined) {
      throw new Error(`No package ${ref}`)
    }
    return pkg
  }
  const rootKey = doc.idOf(doc.root)

  const contents = new LockfileContents(pkg => {
    const id = ids[~pkg]
    if (id === undefined) {
      throw new Error(`No package ${pkg}`)
    }
    return id
  })
  const positions = new Map<string, number>()
  const subjects: number[] = []
  const position = (ref: string) => {
    let at = positions.get(ref)
    if (at === undefined) {
      at = subjects.length
      positions.set(ref, at)
      subjects.push(
        contents.content(
          ref === doc.root
            ? { member: rootKey }
            : { package: packageAt(ref), ...microSBOMListFlags(doc.dependencies(ref)) },
        ),
      )
    }
    return at
  }
  for (const ref of doc.refs) {
    if (ref !== doc.root) {
      position(ref)
    }
  }
  const rootDependencies = doc.dependencies(doc.root)
  // A format's dependencies have no order; a group's `direct` has one.
  const direct = rootDependencies.dependsOn
    .map(ref => ({ ref, id: doc.idOf(ref) }))
    .sort((x, y) => compareCodeUnits(x.id, y.id))
    .map(({ ref }) => position(ref))
  const children: number[][] = []
  // Visits the root's position too when a dependency adds it.
  for (const [ref, at] of positions) {
    children[at] = ref === doc.root ? [] : doc.dependencies(ref).dependsOn.map(position)
  }

  const encoder = new LockfileWorkspace(contents)
  const { groups } = await encoder.addMember(await lockfileGraph(subjects, children), [direct])
  const encoding = await encoder.finish()
  const member = batch.reserve()
  const lockfile = defineLockfile(batch, contents, encoding, () => member)
  batch.define(member, {
    kind: 'member',
    key: rootKey,
    package: packageAt(doc.root),
    dependencyGroups: groups.map(id => {
      const group = lockfile.groups[id]
      if (!group) {
        throw new Error(`The lockfile encoding has no group ${id}`)
      }
      const { direct, replacements } = group
      return batch.add({
        kind: 'dependencyGroup',
        name: doc.group,
        ...microSBOMListFlags(rootDependencies),
        direct,
        replacements,
      })
    }),
  })
  const workspace = batch.add({
    kind: 'workspace',
    root: member,
    members: [member],
    unreached: lockfile.unreached,
  })
  const producerRef = batch.add({
    kind: 'producer',
    tool: doc.tool,
    ...(doc.source === undefined ? {} : { source: doc.source }),
    run: doc.run,
    workspaces: [workspace],
  })
  const node = await batch.commit(node => {
    overlays.atomically(() => {
      state(node(producerRef), ref => node(packageAt(ref)))
    })
  })
  return node(producerRef)
}

export type SingleMemberPackage = {
  readonly node: number
  readonly dependencies: SingleMemberDependencies
}

export function packageIdOf<P>(store: MicroSBOMStore<P>, node: number, unwritable: (message: string) => never): string {
  const id = store.kindOf(node) === 'package' ? store.identity(node, 'id') : undefined
  return id ?? unwritable(`Node ${node} is not a package`)
}

/** By package id: the root member's package first, then walk order. */
export function singleMemberGraph<P>(
  store: MicroSBOMStore<P>,
  producer: number,
  group: string,
  unwritable: (message: string) => never,
): { root: string; packages: ReadonlyMap<string, SingleMemberPackage> } {
  const producerNode = store.readStored(producer)
  if (producerNode.kind !== 'producer') {
    return unwritable(`Node ${producer} is not a producer`)
  }
  const [workspace, ...more] = producerNode.workspaces
  const workspaceNode = workspace === undefined || more.length ? undefined : store.readStored(workspace)
  if (workspaceNode?.kind !== 'workspace') {
    return unwritable('The producer is not one workspace')
  }
  const rootNode = store.readStored(workspaceNode.root)
  if (rootNode.kind !== 'member' || workspaceNode.members.length !== 1 || rootNode.package === undefined) {
    return unwritable('The workspace is not one member with a package')
  }
  const idOf = (pkg: number) => packageIdOf(store, pkg, unwritable)
  const root = idOf(rootNode.package)
  if (root !== rootNode.key) {
    return unwritable(`The root member ${rootNode.key} is not package ${root}`)
  }
  const [first, ...groups] = rootNode.dependencyGroups ?? []
  const groupNode = first === undefined ? undefined : store.readStored(first)
  if (
    groups.length ||
    groupNode?.kind !== 'dependencyGroup' ||
    groupNode.name !== group ||
    groupNode.replacements?.length
  ) {
    return unwritable(`The root member has one group, ${group}, with no replacements`)
  }
  const direct = groupNode.direct ?? []

  const dependencyOf = (node: number) => {
    const stored = store.readStored(node)
    return stored.kind === 'dependency' ? stored : unwritable(`Node ${node} is not a dependency`)
  }
  const targetOf = (node: number) => {
    const dependency = dependencyOf(node)
    return dependency.member === undefined ? idOf(dependency.package) : root
  }
  const packages = new Map<string, SingleMemberPackage>([
    [root, { node: rootNode.package, dependencies: { ...microSBOMListFlags(groupNode), dependsOn: direct.map(targetOf) } }],
  ])
  const seen = new Set<number>()
  const pending = [...direct, ...(workspaceNode.unreached ?? [])]
  for (let node = pending.pop(); node !== undefined; node = pending.pop()) {
    if (seen.has(node)) {
      continue
    }
    seen.add(node)
    const dependency = dependencyOf(node)
    if (dependency.member !== undefined) {
      if (dependency.member !== workspaceNode.root || dependency.dependsOn?.length) {
        return unwritable('A module dependency names the root member, and nothing else')
      }
      continue
    }
    const id = idOf(dependency.package)
    if (packages.has(id)) {
      return unwritable(`Package ${id} has two dependencies`)
    }
    const dependsOn = dependency.dependsOn ?? []
    packages.set(id, {
      node: dependency.package,
      dependencies: { ...microSBOMListFlags(dependency), dependsOn: dependsOn.map(targetOf) },
    })
    for (const target of dependsOn) {
      pending.push(target)
    }
  }
  return { root, packages }
}
