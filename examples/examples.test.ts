import { describe, expect, it } from 'vitest'

import {
  readableText,
  factsSBOMReadable,
} from '@socketsecurity/facts/readable'
import { FACTS_SBOM_SPEC } from '@socketsecurity/facts/document'
import { FactsSBOMOverlays } from '@socketsecurity/facts/overlay'
import { exportFactsSBOM } from '@socketsecurity/facts/facts-sbom-export'
import { importFactsSBOM } from '@socketsecurity/facts/facts-sbom-import'
import { validateFactsSBOM } from '@socketsecurity/facts/validate'

import { build as composition } from './composition/build.js'
import { build as cycle } from './cycle/build.js'
import { build as dependencyGroups } from './dependency-groups/build.js'
import { build as replacement } from './replacement/build.js'
import { build as sharedType } from './shared-type/build.js'
import { build as singleProject } from './single-project/build.js'
import { build as workspaceModules } from './workspace-modules/build.js'

// One record per line, so a record's index is its line number less its block's first.
async function textOf<P, Values>(
  overlays: FactsSBOMOverlays<P, Values>,
): Promise<string> {
  const doc = await overlays.document()
  const blocks: string[] = []
  for (const [block, records] of Object.entries(doc)) {
    if (Array.isArray(records) && records.length > 0) {
      const lines: unknown[] = records
      blocks.push(`  ${JSON.stringify(block)}: [\n${lines.map(record => `    ${JSON.stringify(record)}`).join(',\n')}\n  ]`)
    }
  }
  const header = [
    `  "spec": ${JSON.stringify(FACTS_SBOM_SPEC.name)}`,
    `  "version": ${FACTS_SBOM_SPEC.version}`,
  ]
  return `{\n${[...header, ...blocks].join(',\n')}\n}\n`
}

// `pnpm run examples` rewrites the files.
async function matches<Values>(
  name: string,
  overlays: FactsSBOMOverlays<string, Values>,
): Promise<void> {
  const text = await textOf(overlays)
  const readable = readableText(await factsSBOMReadable(overlays))
  await expect(text).toMatchFileSnapshot(`./${name}/document.json`)
  await expect(readable).toMatchFileSnapshot(`./${name}/readable.json`)
  const streamed: string[] = []
  const chunks = exportFactsSBOM(overlays, { encoding: 'readable', size: 5 })
  for await (const chunk of chunks) {
    streamed.push(chunk)
  }
  expect(streamed.join('')).toBe(readable)
  expect(await validateFactsSBOM(text, overlays.registry)).toEqual([])
  const loaded = await FactsSBOMOverlays.load(
    text,
    (id: string) => id,
    overlays.registry,
  )
  expect(readableText(await factsSBOMReadable(loaded))).toBe(readable)
  const imported = await importFactsSBOM(readable, (id: string) => id, overlays.registry)
  expect(await textOf(imported)).toBe(text)
}

function example<Values>(
  name: string,
  build: () => Promise<FactsSBOMOverlays<string, Values>>,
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
  example('shared-type', sharedType)
  example('composition', composition)
})
