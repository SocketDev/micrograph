import { packageIdOf, singleMemberGraph } from '../lockfile/single-member-graph.js'
import { isJsonObject } from '../util/canonical-json.js'
import { SPDXError, parseSPDXUnranked, spdxJson } from './spdx-document.js'
import { SPDX_GROUP, spdxPackageId } from './spdx-read.js'

import type { MicroSBOMOverlays } from '../overlay/overlay.js'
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
  overlays: MicroSBOMOverlays<P, Values>,
  producer: number,
): Promise<SPDXJsonObject> {
  if (overlays.store.kindOf(producer) !== 'producer') {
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
  const prefix = spdxPackageId(namespace, '')
  const spdxIdOf = (id: string) =>
    id.startsWith(prefix) ? id.slice(prefix.length) : unwritable(`Package ${id} is not of ${namespace}`)
  const graph = singleMemberGraph(overlays.store, producer, SPDX_GROUP, unwritable)
  const values = await packageValues(overlays, producer)
  const packages: SPDXPackage[] = []
  const dependencies = new Map<string, SPDXDependencies>()
  const written = new Set<number>()
  for (const [id, { node, dependencies: stated }] of graph.packages) {
    written.add(node)
    const spdxId = spdxIdOf(id)
    const members = values.members.get(node)
    if (members === undefined) {
      return unwritable(`Package ${spdxId} has no spdx.package value`)
    }
    if (stated.incomplete) {
      return unwritable(`SPDX 2.3 cannot state that ${spdxId} has more dependencies than it lists`)
    }
    packages.push({ spdxId, members })
    dependencies.set(spdxId, {
      statements: values.statements.get(node) ?? [],
      dependsOn: stated.dependsOn.map(spdxIdOf),
      unresolved: stated.unresolved === true,
    })
  }
  for (const pkg of [...values.members.keys(), ...values.statements.keys()]) {
    if (!written.has(pkg)) {
      const spdxId = spdxIdOf(packageIdOf(overlays.store, pkg, unwritable))
      return unwritable(`Package ${spdxId} has SPDX values but is not in the graph`)
    }
  }
  const relationships = (overlays.get('spdx.relationships', [producer]) ?? []).map(relationship =>
    isJsonObject(relationship) ? relationship : unwritable('A relationship is not an object'),
  )
  return statingTheGraph({ rest, namespace, root: spdxIdOf(graph.root), packages, dependencies, relationships })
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
  overlays: MicroSBOMOverlays<P, Values>,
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
