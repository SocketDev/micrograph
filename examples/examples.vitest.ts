import { describe, expect, it } from 'vitest'

import {
  macrographText,
  richSBOMMacrograph,
} from '@socketsecurity/micrograph/macrograph'
import { RichSBOMOverlays } from '@socketsecurity/micrograph/overlay'
import { exportRichSBOM } from '@socketsecurity/micrograph/rich-sbom-export'
import { importRichSBOM } from '@socketsecurity/micrograph/rich-sbom-import'
import { validateRichSBOM } from '@socketsecurity/micrograph/validate'

import { build as composition } from './composition/build.js'
import { build as cycle } from './cycle/build.js'
import { build as dependencyGroups } from './dependency-groups/build.js'
import { build as replacement } from './replacement/build.js'
import { build as sharedBody } from './shared-body/build.js'
import { build as singleProject } from './single-project/build.js'
import { build as workspaceModules } from './workspace-modules/build.js'

// One record per line, so a record's position is its line number less two.
async function micrographText<P, Values>(
  overlays: RichSBOMOverlays<P, Values>,
): Promise<string> {
  const records: string[] = []
  for await (const record of overlays.records()) {
    records.push(`  ${record}`)
  }
  return `[\n${records.join(',\n')}\n]\n`
}

// `pnpm run examples` rewrites the files.
async function matches<Values>(
  name: string,
  overlays: RichSBOMOverlays<string, Values>,
): Promise<void> {
  const micrograph = await micrographText(overlays)
  const macrograph = macrographText(await richSBOMMacrograph(overlays))
  await expect(micrograph).toMatchFileSnapshot(`./${name}/micrograph.json`)
  await expect(macrograph).toMatchFileSnapshot(`./${name}/macrograph.json`)
  const streamed: string[] = []
  const chunks = exportRichSBOM(overlays, { encoding: 'macrograph', size: 5 })
  for await (const chunk of chunks) {
    streamed.push(chunk)
  }
  expect(streamed.join('')).toBe(macrograph)
  const doc: unknown[] = JSON.parse(micrograph)
  expect(await validateRichSBOM(doc, overlays.registry)).toEqual([])
  const loaded = await RichSBOMOverlays.load(
    doc,
    (id: string) => id,
    overlays.registry,
  )
  expect(macrographText(await richSBOMMacrograph(loaded))).toBe(macrograph)
  const imported = await importRichSBOM(macrograph, (id: string) => id, overlays.registry)
  expect(await micrographText(imported)).toBe(micrograph)
}

function example<Values>(
  name: string,
  build: () => Promise<RichSBOMOverlays<string, Values>>,
): void {
  it(name, async () => {
    await matches(name, await build())
  })
}

describe('the examples', () => {
  example('single-project', singleProject)
  example('workspace-modules', workspaceModules)
  example('dependency-groups', dependencyGroups)
  example('replacement', replacement)
  example('cycle', cycle)
  example('shared-body', sharedBody)
  example('composition', composition)
})
