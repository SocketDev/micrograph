import { firstClaim, packageIdOf, sameReadings, singleMemberGraph } from '../lockfile/lockfile.js'
import { isJsonObject } from '../util/canonical-json.js'
import { SPDXError, parseSPDXUnranked, spdxGraphStatements, spdxJson, spdxReadings, spdxRoot } from './spdx-document.js'
import { SPDX_PACKAGE_VALUE_MEMBERS, spdxPackageOverlay } from './spdx-overlays.js'
import { SPDX_GROUP, spdxDocumentRoot, spdxPackageId } from './spdx-read.js'

import type { SingleMemberDependencies } from '../lockfile/lockfile.js'
import type { MicroSBOMOverlays } from '../overlay/overlay.js'
import type {
  SPDXDependencies,
  SPDXDocument,
  SPDXJsonObject,
  SPDXPackage,
} from './spdx-document.js'
import type { JsonValue } from '../util/canonical-json.js'
import type { SPDXOverlayValues } from './spdx-overlays.js'

function unwritable(message: string): never {
  throw new SPDXError('unwritable', message)
}

/** The SPDX JSON document `addSPDX` read as `producer`. */
export async function writeSPDX<P, Values extends SPDXOverlayValues>(
  overlays: MicroSBOMOverlays<P, Values>,
  producer: number,
): Promise<SPDXJsonObject> {
  if (overlays.store.kindOf(producer) !== 'producer') {
    return unwritable(`Node ${producer} is not a producer`)
  }
  const rest = firstClaim(overlays.all('spdx.document', [producer]))
  if (rest === undefined) {
    throw new SPDXError('notRead', `Producer ${producer} was not read from an SPDX document`)
  }
  const namespace = rest['documentNamespace']
  if (typeof namespace !== 'string') {
    return unwritable('The document has no documentNamespace')
  }
  const prefix = spdxPackageId(namespace, '')
  const spdxIdOf = (id: string) =>
    id.startsWith(prefix) ? id.slice(prefix.length) : unwritable(`Package ${id} is not of ${namespace}`)
  const graph = await singleMemberGraph(overlays.store, producer, SPDX_GROUP, spdxDocumentRoot(namespace), unwritable)
  const values = await packageValues(overlays, producer)
  const packages: SPDXPackage[] = []
  const dependencies = new Map<string, SPDXDependencies>()
  const readings = new Map<string, SingleMemberDependencies[]>()
  const written = new Set<number>()
  for (const [id, { node, readings: stated }] of graph.packages) {
    written.add(node)
    const spdxId = spdxIdOf(id)
    packages.push({ spdxId, members: values.members.get(node) ?? {} })
    const graphReadings = stated.map(({ dependsOn, ...flags }) => ({ ...flags, dependsOn: dependsOn.map(spdxIdOf) }))
    readings.set(spdxId, graphReadings.map(spdxStatable))
    const dependsOn = [...new Set(graphReadings.flatMap(reading => reading.dependsOn))]
    dependencies.set(spdxId, {
      dependsOn,
      statements: values.statements.get(node) ?? spdxGraphStatements(spdxId, graphReadings),
    })
  }
  for (const pkg of [...values.members.keys(), ...values.statements.keys()]) {
    if (!written.has(pkg)) {
      const spdxId = spdxIdOf(packageIdOf(overlays.store, pkg, unwritable))
      return unwritable(`Package ${spdxId} has SPDX values but is not in the graph`)
    }
  }
  const relationships = (firstClaim(overlays.all('spdx.relationships', [producer])) ?? []).map(relationship =>
    isJsonObject(relationship) ? relationship : unwritable('A relationship is not an object'),
  )
  const described = graph.root === undefined ? undefined : spdxIdOf(graph.root)
  return statingTheGraph({ rest, namespace, roots: described === undefined ? [] : [described], packages, dependencies, relationships }, readings)
}

// SPDX 2.3 has no marker for more dependencies that do exist; NOASSERTION states they may (11.1.1).
function spdxStatable({ dependsOn, unresolved }: SingleMemberDependencies): SingleMemberDependencies {
  return unresolved ? { dependsOn, unresolved } : { dependsOn }
}

// The overlays' relationships are written verbatim, so the document must read back as the graph.
function statingTheGraph(doc: SPDXDocument, readings: ReadonlyMap<string, readonly SingleMemberDependencies[]>): SPDXJsonObject {
  const json = spdxJson(doc)
  let read: SPDXDocument
  try {
    read = parseSPDXUnranked(json)
  } catch (error) {
    return unwritable(`The document would not read back: ${error instanceof Error ? error.message : String(error)}`)
  }
  if (read.relationships.length !== doc.relationships.length) {
    return unwritable('spdx.relationships and spdx.dependencies do not split the relationships as the reader does')
  }
  const root = spdxRoot(doc)
  if (spdxRoot(read) !== root) {
    return unwritable(`The document would not describe ${root === undefined ? 'no package, or several' : `${root} alone`}`)
  }
  for (const [spdxId, expected] of readings) {
    const stated = read.dependencies.get(spdxId)
    if (!stated || !sameReadings(spdxReadings(stated), expected)) {
      return unwritable(`The relationships stated for ${spdxId} do not state its dependencies`)
    }
  }
  return json
}

async function packageValues<P, Values extends SPDXOverlayValues>(
  overlays: MicroSBOMOverlays<P, Values>,
  producer: number,
): Promise<{
  members: Map<number, SPDXJsonObject>
  statements: Map<number, SPDXJsonObject[]>
}> {
  const members = new Map<number, { [member: string]: JsonValue }>()
  for (const member of SPDX_PACKAGE_VALUE_MEMBERS) {
    const name = spdxPackageOverlay(member)
    const found: Map<number, JsonValue[]> = await overlays.under(name, [producer])
    for (const [pkg, claims] of found) {
      const value = firstClaim(claims)
      if (value === undefined) {
        continue
      }
      const held = members.get(pkg)
      if (held) {
        held[member] = value
      } else {
        members.set(pkg, { [member]: value })
      }
    }
  }
  const statements = new Map<number, SPDXJsonObject[]>()
  for (const [pkg, claims] of await overlays.under('spdx.dependencies', [producer])) {
    const value = firstClaim(claims)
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
