import { isJsonObject } from '../util/canonical-json.js'
import { SPDXError, parseSPDXUnranked, spdxJson } from './spdx-document.js'
import { SPDX_GROUP, spdxPackageId } from './spdx-read.js'

import type { RichSBOMOverlays } from '../overlay/overlay.js'
import type {
  SPDXDependencies,
  SPDXDocument,
  SPDXJsonObject,
  SPDXPackage,
} from './spdx-document.js'
import type { SPDXOverlayValues } from './spdx-overlays.js'

function unwritable(message: string): never {
  throw new SPDXError('unwritable', message)
}

/** The SPDX JSON document `addSPDX` read as `producer`. */
export async function writeSPDX<P, Values extends SPDXOverlayValues>(
  overlays: RichSBOMOverlays<P, Values>,
  producer: number,
): Promise<SPDXJsonObject> {
  const { store } = overlays
  const read = (node: number) => store.readStored(node)
  const producerNode = read(producer)
  if (producerNode.kind !== 'producer') {
    return unwritable(`Node ${producer} is not a producer`)
  }
  const rest = overlays.get('spdx.document', [producer])
  if (rest === undefined) {
    throw new SPDXError('notRead', `Producer ${producer} was not read from an SPDX document`)
  }
  const namespace = rest['documentNamespace']
  if (typeof namespace !== 'string') {
    return unwritable('The document has no documentNamespace')
  }
  const spdxIdOf = (pkg: number) => {
    const id = store.kindOf(pkg) === 'package' ? store.identity(pkg, 'id') : undefined
    const prefix = spdxPackageId(namespace, '')
    if (id === undefined || !id.startsWith(prefix)) {
      return unwritable(`Node ${pkg} is not a package of ${namespace}`)
    }
    return id.slice(prefix.length)
  }
  const [workspace, ...more] = producerNode.workspaces
  const workspaceNode = workspace === undefined || more.length ? undefined : read(workspace)
  if (workspaceNode?.kind !== 'workspace') {
    return unwritable('An SPDX document is one workspace')
  }
  const rootNode = read(workspaceNode.root)
  if (
    rootNode.kind !== 'member' ||
    workspaceNode.members.length !== 1 ||
    rootNode.package === undefined
  ) {
    return unwritable('An SPDX document is one member, the package it describes')
  }
  const root = spdxIdOf(rootNode.package)
  if (spdxPackageId(namespace, root) !== rootNode.key) {
    return unwritable(`The root member ${rootNode.key} is not package ${root}`)
  }
  const [group, ...groups] = rootNode.dependencyGroups ?? []
  const groupNode = group === undefined ? undefined : read(group)
  if (
    groups.length ||
    (groupNode !== undefined &&
      (groupNode.kind !== 'dependencyGroup' ||
        groupNode.name !== SPDX_GROUP ||
        groupNode.replacements?.length))
  ) {
    return unwritable(`The root member has one group, ${SPDX_GROUP}, with no replacements`)
  }
  const direct = groupNode?.kind === 'dependencyGroup' ? (groupNode.direct ?? []) : undefined

  const dependencyOf = (node: number) => {
    const stored = read(node)
    return stored.kind === 'dependency' ? stored : unwritable(`Node ${node} is not a dependency`)
  }
  const targetOf = (node: number) => {
    const dependency = dependencyOf(node)
    return dependency.member === undefined ? spdxIdOf(dependency.package) : root
  }
  const values = await packageValues(overlays, producer)
  const packageOf = new Map<string, number>([[root, rootNode.package]])
  const dependencies = new Map<string, SPDXDependencies>()
  const stated = (spdxId: string, pkg: number, dependsOn: readonly string[] | undefined) => {
    const statements = values.statements.get(pkg) ?? []
    dependencies.set(spdxId, { statements, dependsOn: dependsOn ?? [], unresolved: dependsOn === undefined })
  }
  stated(root, rootNode.package, direct?.map(targetOf))
  const seen = new Set<number>()
  const pending = [...(direct ?? []), ...(workspaceNode.unreached ?? [])]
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
    const spdxId = spdxIdOf(dependency.package)
    if (packageOf.has(spdxId)) {
      return unwritable(`Package ${spdxId} has two dependencies`)
    }
    packageOf.set(spdxId, dependency.package)
    const dependsOn = dependency.unresolved === true ? undefined : (dependency.dependsOn ?? [])
    stated(spdxId, dependency.package, dependsOn?.map(targetOf))
    for (const target of dependsOn ?? []) {
      pending.push(target)
    }
  }

  const packages: SPDXPackage[] = []
  for (const [spdxId, pkg] of packageOf) {
    const members = values.members.get(pkg)
    if (members === undefined) {
      return unwritable(`Package ${spdxId} has no spdx.package value`)
    }
    packages.push({ spdxId, members })
  }
  const written = new Set(packageOf.values())
  for (const pkg of [...values.members.keys(), ...values.statements.keys()]) {
    if (!written.has(pkg)) {
      return unwritable(`Package ${spdxIdOf(pkg)} has SPDX values but is not in the graph`)
    }
  }
  const relationships = (overlays.get('spdx.relationships', [producer]) ?? []).map(relationship =>
    isJsonObject(relationship) ? relationship : unwritable('A relationship is not an object'),
  )
  return statingTheGraph({ rest, namespace, root, packages, dependencies, relationships })
}

// The overlays' relationships are written verbatim, so the document must read back as the graph.
function statingTheGraph(doc: SPDXDocument): SPDXJsonObject {
  const json = spdxJson(doc)
  let read: SPDXDocument
  try {
    read = parseSPDXUnranked(json)
  } catch (error) {
    return unwritable(`The document would not read back: ${error instanceof Error ? error.message : String(error)}`)
  }
  if (read.root !== doc.root) {
    return unwritable(`The document would describe ${read.root}, not ${doc.root}`)
  }
  const same = (x: readonly string[], y: readonly string[]) => {
    const xs = new Set(x)
    const ys = new Set(y)
    return xs.size === ys.size && [...xs].every(id => ys.has(id))
  }
  for (const [spdxId, { dependsOn, unresolved }] of doc.dependencies) {
    const stated = read.dependencies.get(spdxId)
    if (stated?.unresolved !== unresolved || !same(stated.dependsOn, dependsOn)) {
      return unwritable(`The relationships stated for ${spdxId} do not state its dependencies`)
    }
  }
  return json
}

async function packageValues<P, Values extends SPDXOverlayValues>(
  overlays: RichSBOMOverlays<P, Values>,
  producer: number,
): Promise<{
  members: Map<number, SPDXJsonObject>
  statements: Map<number, SPDXJsonObject[]>
}> {
  const members = new Map<number, SPDXJsonObject>()
  for (const [pkg, [value]] of await overlays.under('spdx.package', [producer])) {
    if (value !== undefined) {
      members.set(pkg, value)
    }
  }
  const statements = new Map<number, SPDXJsonObject[]>()
  for (const [pkg, [value]] of await overlays.under('spdx.dependencies', [producer])) {
    if (value !== undefined) {
      statements.set(
        pkg,
        value.map(statement =>
          isJsonObject(statement) ? statement : unwritable('A dependency relationship is not an object'),
        ),
      )
    }
  }
  return { members, statements }
}
