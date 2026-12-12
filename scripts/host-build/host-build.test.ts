import { mkdtempSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

import { describe, expect, it } from 'vitest'

import { validateMicroSBOM } from '@socketsecurity/micrograph/validate'

import { HOST_REGISTRY, hostBuild } from './host-build.ts'

describe('host build', () => {
  it('records the walk it times as a valid document, the same for the same seed', async () => {
    const out = join(mkdtempSync(join(tmpdir(), 'host-build-')), 'doc.json')
    const baseline = await hostBuild('baseline', 200_000, 3, undefined)
    const record = await hostBuild('record', 200_000, 3, out)
    expect(record.counts.uses).toBe(baseline.counts.uses)
    expect(record.counts.values).toBeGreaterThan(record.counts.uses)
    const text = readFileSync(out, 'utf8')
    expect(Buffer.byteLength(text)).toBe(record.bytes)
    expect(await validateMicroSBOM(text, HOST_REGISTRY)).toEqual([])
    expect((await hostBuild('record', 200_000, 3, undefined)).digest).toBe(record.digest)
  })
})
