import { firstClaim, sameReadings, singleMemberGraph } from '../lockfile/lockfile.js'
import { CycloneDXError, checkCycloneDXServiceEntries, cycloneDXCompleteness, cycloneDXJson, cycloneDXServices } from './cyclonedx-bom.js'
import {
  CYCLONEDX_COMPONENT_MEMBERS,
  cycloneDXComponentOverlay,
} from './cyclonedx-overlays.js'
import { CYCLONEDX_BOM_ROOT, CYCLONEDX_GROUP, cycloneDXEntries, cycloneDXEntriesOf, cycloneDXReadings } from './cyclonedx-read.js'

import type { FactsSBOMOverlays } from '../overlay/overlay.js'
import type { SBOMCompleteness } from '../projection/sbom-projection.js'
import type { JsonValue } from '../util/canonical-json.js'
import type {
  CycloneDXBom,
  CycloneDXComponent,
  CycloneDXEntries,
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
  overlays: FactsSBOMOverlays<P, Values>,
  producer: number,
): Promise<CycloneDXJsonObject> {
  return cycloneDXJson(await cycloneDXBomOf(overlays, producer))
}

export async function cycloneDXBomOf<P, Values extends CycloneDXOverlayValues>(
  overlays: FactsSBOMOverlays<P, Values>,
  producer: number,
): Promise<CycloneDXBom> {
  if (overlays.store.kindOf(producer) !== 'producer') {
    return unwritable(`Node ${producer} is not a producer`)
  }
  const rest = firstClaim(overlays.all('cyclonedx.bom', [producer]))
  if (rest === undefined) {
    throw new CycloneDXError('notRead', `Producer ${producer} was not read from a CycloneDX BOM`)
  }
  const { root, packages } = await singleMemberGraph(overlays.store, producer, CYCLONEDX_GROUP, CYCLONEDX_BOM_ROOT, unwritable)
  const values = await componentValues(overlays, producer)
  let completeness: ReadonlyMap<string, readonly SBOMCompleteness[]>
  let services: ReadonlySet<string>
  try {
    completeness = cycloneDXCompleteness(rest, new Set(packages.keys()))
    services = cycloneDXServices(rest['services'])
    checkCycloneDXServiceEntries(rest['dependencies'], services, packages)
  } catch (error) {
    return unwritable(`The BOM's compositions and services would not read back: ${error instanceof Error ? error.message : String(error)}`)
  }
  const dependencies = new Map<string, CycloneDXEntries>()
  const components: CycloneDXComponent[] = []
  for (const [ref, { node, readings }] of packages) {
    const stated = completeness.get(ref)
    const held = values.dependencies.get(node)
    const entries = held === undefined ? cycloneDXEntries(readings, stated) : cycloneDXEntriesOf(held)
    for (const { dependsOn } of entries) {
      if (new Set(dependsOn).size !== dependsOn.length) {
        return unwritable(`An entry of ${ref} lists a ref twice`)
      }
      const unknown = dependsOn.find(target => !packages.has(target) && !services.has(target))
      if (unknown !== undefined) {
        return unwritable(`Component ${ref} would depend on ${unknown}, which the BOM does not have`)
      }
    }
    if (!sameReadings(cycloneDXReadings(entries, stated, services), readings)) {
      return unwritable(`The BOM's entries and compositions do not state the dependencies of ${ref}`)
    }
    if (entries.length) {
      dependencies.set(ref, entries)
    }
    const members = values.members.get(node) ?? new Map<CycloneDXComponentMember, JsonValue>()
    const purls = [...(values.purlIsRef.has(node) ? [ref] : []), ...(values.purls.get(node) ?? [])]
    const purl = firstClaim(purls)
    if (purl !== undefined) {
      members.set('purl', purl)
    }
    components.push({ bomRef: ref, members, parent: values.parent.get(node) })
  }
  return { rest, root, components, dependencies }
}

async function componentValues<P, Values extends CycloneDXOverlayValues>(
  overlays: FactsSBOMOverlays<P, Values>,
  producer: number,
): Promise<{
  members: Map<number, Map<CycloneDXComponentMember, JsonValue>>
  purls: Map<number, readonly string[]>
  parent: Map<number, string>
  dependencies: Map<number, Values['cyclonedx.dependencies']>
  purlIsRef: Map<number, true>
}> {
  const first = <T>(found: Map<number, T[]>) => {
    const values = new Map<number, T>()
    for (const [pkg, claims] of found) {
      const value = firstClaim(claims)
      if (value !== undefined) {
        values.set(pkg, value)
      }
    }
    return values
  }
  const members = new Map<number, Map<CycloneDXComponentMember, JsonValue>>()
  for (const member of CYCLONEDX_COMPONENT_MEMBERS) {
    if (member === 'purl') {
      continue
    }
    const name = cycloneDXComponentOverlay(member)
    const found: Map<number, JsonValue[]> = await overlays.under(name, [producer])
    for (const [pkg, value] of first(found)) {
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
    purls: await overlays.under('cyclonedx.purl', [producer]),
    parent: first(await overlays.under('cyclonedx.parent', [producer])),
    dependencies: first(await overlays.under('cyclonedx.dependencies', [producer])),
    purlIsRef: first(await overlays.under('cyclonedx.purlIsRef', [producer])),
  }
}
