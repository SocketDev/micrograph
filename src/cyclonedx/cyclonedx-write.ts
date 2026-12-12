import { singleClaim, singleMemberGraph } from '../lockfile/lockfile.js'
import { CycloneDXError, cycloneDXCompleteness, cycloneDXJson } from './cyclonedx-bom.js'
import {
  CYCLONEDX_COMPONENT_MEMBERS,
  cycloneDXComponentOverlay,
} from './cyclonedx-overlays.js'
import { CYCLONEDX_GROUP, cycloneDXDependencies } from './cyclonedx-read.js'

import type { MicroSBOMOverlays } from '../overlay/overlay.js'
import type { SBOMCompleteness } from '../projection/sbom-projection.js'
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
  overlays: MicroSBOMOverlays<P, Values>,
  producer: number,
): Promise<CycloneDXJsonObject> {
  return cycloneDXJson(await cycloneDXBomOf(overlays, producer))
}

export async function cycloneDXBomOf<P, Values extends CycloneDXOverlayValues>(
  overlays: MicroSBOMOverlays<P, Values>,
  producer: number,
): Promise<CycloneDXBom> {
  if (overlays.store.kindOf(producer) !== 'producer') {
    return unwritable(`Node ${producer} is not a producer`)
  }
  const rest = singleClaim(overlays.all('cyclonedx.bom', [producer]), `Producer ${producer}'s cyclonedx.bom`, unwritable)
  if (rest === undefined) {
    throw new CycloneDXError('notRead', `Producer ${producer} was not read from a CycloneDX BOM`)
  }
  const { root, packages } = await singleMemberGraph(overlays.store, producer, CYCLONEDX_GROUP, unwritable)
  const values = await componentValues(overlays, producer)
  let completeness: ReadonlyMap<string, SBOMCompleteness>
  try {
    completeness = cycloneDXCompleteness(rest, new Set(packages.keys()))
  } catch (error) {
    return unwritable(`The BOM's compositions would not read back: ${error instanceof Error ? error.message : String(error)}`)
  }
  const dependencies = new Map<string, CycloneDXDependency>()
  const components: CycloneDXComponent[] = []
  for (const [ref, { node, dependencies: stated }] of packages) {
    const { dependsOn } = stated
    if (
      dependsOn.length ||
      values.entry.has(node) ||
      (!completeness.has(ref) && !stated.unresolved)
    ) {
      dependencies.set(ref, { dependsOn, provides: values.provides.get(node) })
    } else if (values.provides.has(node)) {
      return unwritable(`Component ${ref} provides components but has no dependencies entry`)
    }
    // Entries come from the graph and compositions from `cyclonedx.bom`.
    const read = cycloneDXDependencies(dependencies, completeness, ref)
    if (read.unresolved !== stated.unresolved || read.incomplete !== stated.incomplete) {
      return unwritable(`The BOM's entries and compositions do not state the dependencies of ${ref}`)
    }
    const members = values.members.get(node) ?? new Map<CycloneDXComponentMember, JsonValue>()
    if (values.purlIsRef.has(node)) {
      const purl = members.get('purl')
      if (purl !== undefined && purl !== ref) {
        return unwritable(`Component ${ref} states cyclonedx.purlIsRef and another cyclonedx.purl`)
      }
      members.set('purl', ref)
    }
    components.push({ bomRef: ref, members, parent: values.parent.get(node) })
  }
  return { rest, root, components, dependencies }
}

async function componentValues<P, Values extends CycloneDXOverlayValues>(
  overlays: MicroSBOMOverlays<P, Values>,
  producer: number,
): Promise<{
  members: Map<number, Map<CycloneDXComponentMember, JsonValue>>
  parent: Map<number, string>
  provides: Map<number, readonly string[]>
  entry: Map<number, true>
  purlIsRef: Map<number, true>
}> {
  const one = <T>(found: Map<number, T[]>, name: string) => {
    const values = new Map<number, T>()
    for (const [pkg, claims] of found) {
      const value = singleClaim(claims, `Package ${pkg}'s ${name}`, unwritable)
      if (value !== undefined) {
        values.set(pkg, value)
      }
    }
    return values
  }
  const members = new Map<number, Map<CycloneDXComponentMember, JsonValue>>()
  for (const member of CYCLONEDX_COMPONENT_MEMBERS) {
    const name = cycloneDXComponentOverlay(member)
    const found: Map<number, JsonValue[]> = await overlays.under(name, [producer])
    for (const [pkg, value] of one(found, name)) {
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
    parent: one(await overlays.under('cyclonedx.parent', [producer]), 'cyclonedx.parent'),
    provides: one(await overlays.under('cyclonedx.provides', [producer]), 'cyclonedx.provides'),
    entry: one(await overlays.under('cyclonedx.entry', [producer]), 'cyclonedx.entry'),
    purlIsRef: one(await overlays.under('cyclonedx.purlIsRef', [producer]), 'cyclonedx.purlIsRef'),
  }
}
