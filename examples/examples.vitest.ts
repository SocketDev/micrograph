import { describe, expect, it } from 'vitest'

import {
  inlineRichSBOM,
  inlinedRichSBOMText,
} from '@socketsecurity/micrograph/inlined'
import { RichSBOMOverlays } from '@socketsecurity/micrograph/overlay'
import { validateRichSBOM } from '@socketsecurity/micrograph/validate'

import { build as composition } from './composition/build.js'
import { build as cycle } from './cycle/build.js'
import { build as dependencyGroups } from './dependency-groups/build.js'
import { build as replacement } from './replacement/build.js'
import { build as sharedBody } from './shared-body/build.js'
import { build as singleProject } from './single-project/build.js'
import { build as workspaceModules } from './workspace-modules/build.js'

// One record per line, so a record's position is its line number less two.
async function compactText<P, Values>(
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
  const compact = await compactText(overlays)
  const inlined = inlinedRichSBOMText(await inlineRichSBOM(overlays))
  await expect(compact).toMatchFileSnapshot(`./${name}/compact.json`)
  await expect(inlined).toMatchFileSnapshot(`./${name}/inlined.json`)
  const doc: unknown[] = JSON.parse(compact)
  expect(await validateRichSBOM(doc, overlays.registry)).toEqual([])
  const loaded = await RichSBOMOverlays.load(
    doc,
    (id: string) => id,
    overlays.registry,
  )
  expect(inlinedRichSBOMText(await inlineRichSBOM(loaded))).toBe(inlined)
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
