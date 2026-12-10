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
  const idOf = (pkg: number) => {
    const id = store.kindOf(pkg) === 'package' ? store.identity(pkg, 'id') : undefined
    return id ?? unwritable(`Node ${pkg} is not a package`)
  }
  const rootRef = idOf(rootNode.package)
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
  const direct = groupNode?.kind === 'dependencyGroup' ? (groupNode.direct ?? []) : undefined

  const values = await componentValues(overlays, producer)
  const dependencyOf = (node: number) => {
    const stored = read(node)
    return stored.kind === 'dependency' ? stored : unwritable(`Node ${node} is not a dependency`)
  }
  const refOf = (node: number) => {
    const dependency = dependencyOf(node)
    return dependency.member === undefined ? idOf(dependency.package) : rootRef
  }
  const dependencies = new Map<string, CycloneDXDependency>()
  const entry = (ref: string, pkg: number, dependsOn: readonly number[]) => {
    dependencies.set(ref, { dependsOn: dependsOn.map(refOf), provides: values.provides.get(pkg) })
  }
  if (direct) {
    entry(rootRef, rootNode.package, direct)
  }
  const packageOf = new Map<string, number>([[rootRef, rootNode.package]])
  const seen = new Set<number>()
  const pending = [...(direct ?? []), ...(workspaceNode.unreached ?? [])]
  for (let node = pending.pop(); node !== undefined; node = pending.pop()) {
    if (seen.has(node)) {
      continue
    }
    seen.add(node)
    const dependency = dependencyOf(node)
    if (dependency.member !== undefined) {
      if (dependency.member !== root || dependency.dependsOn?.length) {
        return unwritable('A module dependency names the root member, and nothing else')
      }
      continue
    }
    const ref = idOf(dependency.package)
    if (packageOf.has(ref)) {
      return unwritable(`Component ${ref} has two dependencies`)
    }
    packageOf.set(ref, dependency.package)
    if (dependency.unresolved !== true) {
      const dependsOn = dependency.dependsOn ?? []
      entry(ref, dependency.package, dependsOn)
      for (const target of dependsOn) {
        pending.push(target)
      }
    }
  }

  const components: CycloneDXComponent[] = []
  for (const [ref, pkg] of packageOf) {
    if (values.provides.has(pkg) && !dependencies.has(ref)) {
      return unwritable(`Component ${ref} provides components but has no dependencies entry`)
    }
    components.push({
      bomRef: ref,
      members: values.members.get(pkg) ?? new Map(),
      parent: values.parent.get(pkg),
    })
  }
  return { rest, root: rootRef, components, dependencies }
}

async function componentValues<P, Values extends CycloneDXOverlayValues>(
  overlays: RichSBOMOverlays<P, Values>,
  producer: number,
): Promise<{
  members: Map<number, Map<CycloneDXComponentMember, JsonValue>>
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
  const members = new Map<number, Map<CycloneDXComponentMember, JsonValue>>()
  for (const member of CYCLONEDX_COMPONENT_MEMBERS) {
    const found: Map<number, JsonValue[]> = await overlays.under(
      cycloneDXComponentOverlay(member),
      [producer],
    )
    for (const [pkg, value] of one(found)) {
      const held = members.get(pkg)
      if (held) {
        held.set(member, value)
      } else {
        members.set(pkg, new Map([[member, value]]))
      }
    }
  }
  return {
    members,
    parent: one(await overlays.under('cyclonedx.parent', [producer])),
    provides: one(await overlays.under('cyclonedx.provides', [producer])),
  }
}
