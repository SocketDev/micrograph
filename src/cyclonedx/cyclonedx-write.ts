import { CycloneDXError, cycloneDXJson } from './cyclonedx-bom.js'
import {
  CYCLONEDX_COMPONENT_MEMBERS,
  cycloneDXComponentOverlay,
} from './cyclonedx-overlays.js'
import { CYCLONEDX_GROUP } from './cyclonedx-read.js'

import type { RichSBOMOverlays } from '../overlay/overlay.js'
import type { JsonValue } from '../util/canonical-json.js'
import type {
  CycloneDXBom,
  CycloneDXComponent,
  CycloneDXDependency,
  CycloneDXJsonObject,
} from './cyclonedx-bom.js'
import type {
  CycloneDXComponentMember,
  CycloneDXOverlayValues,
} from './cyclonedx-overlays.js'

function unwritable(message: string): never {
  throw new CycloneDXError('unwritable', message)
}

/** The CycloneDX JSON BOM `addCycloneDX` read as `producer`. */
export async function writeCycloneDX<P, Values extends CycloneDXOverlayValues>(
  overlays: RichSBOMOverlays<P, Values>,
  producer: number,
): Promise<CycloneDXJsonObject> {
  return cycloneDXJson(await cycloneDXBomOf(overlays, producer))
}

export async function cycloneDXBomOf<P, Values extends CycloneDXOverlayValues>(
  overlays: RichSBOMOverlays<P, Values>,
  producer: number,
): Promise<CycloneDXBom> {
  const { store } = overlays
  const read = (node: number) => store.readStored(node)
  const producerNode = read(producer)
  if (producerNode.kind !== 'producer') {
    return unwritable(`Node ${producer} is not a producer`)
  }
  const rest = overlays.get('cyclonedx.bom', [producer])
  if (rest === undefined) {
    throw new CycloneDXError('notRead', `Producer ${producer} was not read from a CycloneDX BOM`)
  }
  const [workspace, ...more] = producerNode.workspaces
  const workspaceNode = workspace === undefined || more.length ? undefined : read(workspace)
  if (workspaceNode?.kind !== 'workspace') {
    return unwritable('A CycloneDX BOM is one workspace')
  }
  const { root } = workspaceNode
  const rootNode = read(root)
  if (
    rootNode.kind !== 'member' ||
    workspaceNode.members.length !== 1 ||
    rootNode.package === undefined
  ) {
    return unwritable('A CycloneDX BOM is one member, its root component')
  }
  const rootRef = idOf(read(rootNode.package))
  if (rootRef !== rootNode.key) {
    return unwritable(`The root member ${rootNode.key} is not component ${rootRef}`)
  }
  const [group, ...groups] = rootNode.dependencyGroups ?? []
  const groupNode = group === undefined ? undefined : read(group)
  if (
    groups.length ||
    (groupNode !== undefined &&
      (groupNode.kind !== 'dependencyGroup' ||
        groupNode.name !== CYCLONEDX_GROUP ||
        groupNode.replacements?.length))
  ) {
    return unwritable(`The root member has one group, ${CYCLONEDX_GROUP}, with no replacements`)
  }

  const refOf = (dependency: number) => {
    const node = read(dependency)
    if (node.kind !== 'dependency') {
      return unwritable(`Node ${dependency} is not a dependency`)
    }
    return node.member === undefined ? idOf(read(node.package)) : rootRef
  }
  const dependencies = new Map<string, CycloneDXDependency>()
  if (groupNode?.kind === 'dependencyGroup') {
    dependencies.set(rootRef, {
      dependsOn: (groupNode.direct ?? []).map(refOf),
      provides: undefined,
    })
  }
  const packageOf = new Map<string, number>([[rootRef, rootNode.package]])
  const seen = new Set<number>()
  const pending = [
    ...(groupNode?.kind === 'dependencyGroup' ? (groupNode.direct ?? []) : []),
    ...(workspaceNode.unreached ?? []),
  ]
  for (let dependency = pending.pop(); dependency !== undefined; dependency = pending.pop()) {
    if (seen.has(dependency)) {
      continue
    }
    seen.add(dependency)
    const node = read(dependency)
    if (node.kind !== 'dependency') {
      return unwritable(`Node ${dependency} is not a dependency`)
    }
    if (node.member !== undefined) {
      if (node.member !== root || node.dependsOn?.length) {
        return unwritable('A module dependency names the root member, and nothing else')
      }
      continue
    }
    const ref = idOf(read(node.package))
    if (packageOf.has(ref)) {
      return unwritable(`Component ${ref} has two dependencies`)
    }
    packageOf.set(ref, node.package)
    if (node.unresolved !== true) {
      const dependsOn = node.dependsOn ?? []
      dependencies.set(ref, { dependsOn: dependsOn.map(refOf), provides: undefined })
      pending.push(...dependsOn)
    }
  }

  const values = await componentValues(overlays, producer)
  const components: CycloneDXComponent[] = []
  for (const [ref, pkg] of packageOf) {
    const members = new Map<CycloneDXComponentMember, JsonValue>()
    for (const member of CYCLONEDX_COMPONENT_MEMBERS) {
      const value = values.members.get(member)?.get(pkg)
      if (value !== undefined) {
        members.set(member, value)
      }
    }
    const provides = values.provides.get(pkg)
    if (provides !== undefined) {
      const entry = dependencies.get(ref)
      if (!entry) {
        return unwritable(`Component ${ref} provides components but has no dependencies entry`)
      }
      dependencies.set(ref, { ...entry, provides })
    }
    components.push({ bomRef: ref, members, parent: values.parent.get(pkg) })
  }
  return { rest, root: rootRef, components, dependencies }
}

function idOf(node: { kind: string; id?: string }): string {
  return node.kind === 'package' && node.id !== undefined
    ? node.id
    : unwritable('A dependency names no package')
}

async function componentValues<P, Values extends CycloneDXOverlayValues>(
  overlays: RichSBOMOverlays<P, Values>,
  producer: number,
): Promise<{
  members: Map<CycloneDXComponentMember, Map<number, JsonValue>>
  parent: Map<number, string>
  provides: Map<number, readonly string[]>
}> {
  const one = <T>(found: Map<number, T[]>) => {
    const values = new Map<number, T>()
    for (const [pkg, [value]] of found) {
      if (value !== undefined) {
        values.set(pkg, value)
      }
    }
    return values
  }
  const members = new Map<CycloneDXComponentMember, Map<number, JsonValue>>()
  for (const member of CYCLONEDX_COMPONENT_MEMBERS) {
    const found: Map<number, JsonValue[]> = await overlays.under(
      cycloneDXComponentOverlay(member),
      [producer],
    )
    members.set(member, one(found))
  }
  return {
    members,
    parent: one(await overlays.under('cyclonedx.parent', [producer])),
    provides: one(await overlays.under('cyclonedx.provides', [producer])),
  }
}
