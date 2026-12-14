import { readFileSync, writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

import { generateMicroSBOMModule, generateMicroSBOMSpecModule } from '@socketsecurity/micrograph/fact-generate'

const ROOT = new URL('../../', import.meta.url)
const SPEC = 'crates/micrograph/src/query/facts/micro-sbom.spec.json'
const REGISTRIES = ['src/overlay/micro-sbom-overlays.json', 'src/cyclonedx/cyclonedx-overlays.json', 'src/spdx/spdx-overlays.json']
const CLIENTS = [
  ['test/helpers/example-facts.json', 'test/helpers/example-facts.generated.ts'],
  ['scripts/host-build/host-facts.json', 'scripts/host-build/host-facts.generated.ts'],
  ['scripts/stress/stress-facts.json', 'scripts/stress/stress-facts.generated.ts'],
] as const

const read = (path: string): unknown => JSON.parse(readFileSync(new URL(path, ROOT), 'utf8'))

/** Each generated fact module's path from the repository root, and its text. */
export function factModules(): ReadonlyMap<string, string> {
  return new Map([
    [
      'src/facts/micro-sbom-facts.generated.ts',
      generateMicroSBOMSpecModule(read(SPEC), REGISTRIES.map(read), { source: `${SPEC} and the built-in registries` }),
    ],
    ...CLIENTS.map(([declarations, module]) => [module, generateMicroSBOMModule(read(declarations), { source: declarations })] as const),
  ])
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  for (const [module, text] of factModules()) {
    writeFileSync(new URL(module, ROOT), text)
  }
}
