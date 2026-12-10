import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

import { describe, expect, it } from 'vitest'

import { CYCLONEDX_FULL } from '../../src/testing/test-cyclonedx.js'
import { SPDX_FULL } from '../../src/testing/test-spdx.js'
import { readmeSizes, sizesFingerprint, writeSizes } from './sizes.js'

import type { SizesFormat } from './sizes.js'

const README = fileURLToPath(new URL('../../README.md', import.meta.url))
const CACHE = fileURLToPath(new URL('../../.sizes', import.meta.url))
const FIXTURES = [
  ['cyclonedx', CYCLONEDX_FULL],
  ['spdx', SPDX_FULL],
] as const satisfies readonly (readonly [SizesFormat, unknown])[]

describe('the README size table', () => {
  it.runIf(process.env['MICROGRAPH_SIZES'] === '1')(
    'is written by `pnpm run sizes`',
    async () => {
      await writeSizes(README, CACHE, await sizesFingerprint(FIXTURES))
    },
    1_800_000,
  )

  it('was written by the writers as they are; else run `pnpm run sizes`', async () => {
    expect(readmeSizes(readFileSync(README, 'utf8'))).toEqual({
      fingerprint: await sizesFingerprint(FIXTURES),
      edited: false,
    })
  })
})
