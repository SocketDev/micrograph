import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

import { defineConfig } from 'vitest/config'

const { exports }: { exports: Record<string, unknown> } = JSON.parse(
  readFileSync(new URL('./package.json', import.meta.url), 'utf8'),
)

// Only the subpaths the package exports, so the examples use its public API.
export default defineConfig({
  resolve: {
    alias: Object.keys(exports).map(subpath => ({
      find: `@socketsecurity/rich-sbom${subpath.slice(1)}`,
      replacement: fileURLToPath(
        new URL(`./src${subpath.slice(1)}.ts`, import.meta.url),
      ),
    })),
  },
  test: {
    include: ['src/**/*.vitest.ts', 'examples/**/*.vitest.ts'],
  },
})
