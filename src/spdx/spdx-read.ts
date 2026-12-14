import { addSingleMemberProducer } from '../lockfile/lockfile.js'
import { SPDX_DOCUMENT_ID, parseSPDX, spdxReadings, spdxRoot, spdxStatesOnlyTheGraph } from './spdx-document.js'
import { spdxRun } from './spdx-equivalence.js'
import { SPDX_PACKAGE_VALUE_MEMBERS, spdxPackageOverlay } from './spdx-overlays.js'

import type { SingleMemberDocumentRoot } from '../lockfile/lockfile.js'
import type { FactsSBOMOverlays } from '../overlay/overlay.js'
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

/** The document as the root member, where it describes no one package: keyed by its URI, stating no dependencies. */
export function spdxDocumentRoot(namespace: string): SingleMemberDocumentRoot {
  return { key: spdxPackageId(namespace, SPDX_DOCUMENT_ID), readings: [{ dependsOn: [] }] }
}

export async function addSPDX<Values extends SPDXOverlayValues>(
  overlays: FactsSBOMOverlays<string, Values>,
  json: unknown,
  options: SPDXReadOptions = {},
): Promise<number> {
  const doc = parseSPDX(json)
  return read(overlays, doc, spdxRun(json), options)
}

async function read<Values extends SPDXOverlayValues>(
  overlays: FactsSBOMOverlays<string, Values>,
  doc: SPDXDocument,
  run: string,
  options: SPDXReadOptions,
): Promise<number> {
  const dependenciesOf = (spdxId: string) => {
    const found = doc.dependencies.get(spdxId)
    if (!found) {
      throw new Error(`No dependencies of ${spdxId}`)
    }
    return found
  }
  const described = spdxRoot(doc)
  return addSingleMemberProducer(
    overlays,
    {
      tool: SPDX_TOOL,
      source: options.source,
      run,
      group: SPDX_GROUP,
      root: described === undefined ? spdxDocumentRoot(doc.namespace) : { ref: described },
      refs: doc.packages.map(({ spdxId }) => spdxId),
      idOf: spdxId => spdxPackageId(doc.namespace, spdxId),
      readings: spdxId => spdxReadings(dependenciesOf(spdxId)),
    },
    (producer, packageAt) => {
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
    },
  )
}
