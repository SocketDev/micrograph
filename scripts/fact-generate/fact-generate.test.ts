import { readFileSync } from 'node:fs'

import { describe, expect, it } from 'vitest'

import { factModules } from './fact-generate.ts'

describe('generated fact modules', () => {
  it('are what `pnpm run generate` writes', () => {
    for (const [module, text] of factModules()) {
      expect(readFileSync(new URL(`../../${module}`, import.meta.url), 'utf8'), module).toBe(text)
    }
  })
})
