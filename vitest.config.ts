import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

import { defineConfig } from 'vitest/config'

const { exports }: { exports: Record<string, { default: string }> } =
  JSON.parse(readFileSync(new URL('./package.json', import.meta.url), 'utf8'))

// Only the subpaths the package exports, so the examples use its public API.
export default defineConfig({
  resolve: {
    alias: Object.entries(exports).map(([subpath, entry]) => ({
      find: `@socketsecurity/micrograph${subpath.slice(1)}`,
      replacement: fileURLToPath(
        new URL(
          entry.default.replace(/^\.\/dist\//, './src/').replace(/\.js$/, '.ts'),
          import.meta.url,
        ),
      ),
    })),
  },
  test: {
    include: ['src/**/*.vitest.ts', 'examples/**/*.vitest.ts', 'scripts/**/*.vitest.ts'],
    globalSetup: ['src/testing/test-isolation-setup.ts'],
  },
})
