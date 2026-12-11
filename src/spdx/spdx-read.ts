import { addSingleMemberProducer } from '../lockfile/single-member-graph.js'
import { readOncePerSource } from '../store/source-reads.js'
import { SPDXError, parseSPDX, spdxStatesOnlyTheGraph } from './spdx-document.js'
import { SPDX_PACKAGE_VALUE_MEMBERS, spdxPackageOverlay } from './spdx-overlays.js'

import type { MicroSBOMOverlays } from '../overlay/overlay.js'
import type { SPDXDocument } from './spdx-document.js'
import type { SPDXOverlayValues } from './spdx-overlays.js'

export const SPDX_TOOL = 'spdx'
export const SPDX_GROUP = 'dependencies'

export type SPDXReadOptions = {
  // The document's path, relative to whatever the host reads it from.
  readonly source?: string
}

/** The package id of an element: SPDX 2.3, section 6.5, joins them with `#`. */
export function spdxPackageId(namespace: string, spdxId: string): string {
  return `${namespace}#${spdxId}`
}

export async function addSPDX<Values extends SPDXOverlayValues>(
  overlays: MicroSBOMOverlays<string, Values>,
  json: unknown,
  options: SPDXReadOptions = {},
): Promise<number> {
  const doc = parseSPDX(json)
  return readOncePerSource(
    overlays.store,
    SPDX_TOOL,
    options.source,
    () =>
      new SPDXError(
        'sameProducer',
        `The store holds a document read from ${options.source ?? 'no source'}: two documents need sources of their own`,
      ),
    () => read(overlays, doc, options),
  )
}

async function read<Values extends SPDXOverlayValues>(
  overlays: MicroSBOMOverlays<string, Values>,
  doc: SPDXDocument,
  options: SPDXReadOptions,
): Promise<number> {
  const dependenciesOf = (spdxId: string) => {
    const found = doc.dependencies.get(spdxId)
    if (!found) {
      throw new Error(`No dependencies of ${spdxId}`)
    }
    return found
  }
  const { producer, packageAt } = await addSingleMemberProducer(overlays.store, {
    tool: SPDX_TOOL,
    source: options.source,
    group: SPDX_GROUP,
    root: doc.root,
    refs: doc.packages.map(({ spdxId }) => spdxId),
    idOf: spdxId => spdxPackageId(doc.namespace, spdxId),
    dependencies: spdxId => {
      const { unresolved, dependsOn } = dependenciesOf(spdxId)
      return unresolved ? { dependsOn, unresolved } : { dependsOn }
    },
  })
  overlays.state('spdx.document', [producer], doc.rest)
  if (doc.relationships.length) {
    overlays.state('spdx.relationships', [producer], doc.relationships)
  }
  for (const { spdxId, members } of doc.packages) {
    const path = [producer, packageAt(spdxId)]
    for (const member of SPDX_PACKAGE_VALUE_MEMBERS) {
      const value = members[member]
      if (value !== undefined) {
        overlays.state(spdxPackageOverlay(member), path, value)
      }
    }
    const dependencies = dependenciesOf(spdxId)
    if (!spdxStatesOnlyTheGraph(spdxId, dependencies)) {
      overlays.state('spdx.dependencies', path, dependencies.statements)
    }
  }
  return producer
}
