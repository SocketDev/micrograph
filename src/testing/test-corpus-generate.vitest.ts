import { mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs'
import { dirname, join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'

import { describe, expect, it } from 'vitest'

import { CORPUS_SEEDS, generatedCorpus } from './test-corpus-generate.js'

const COMMITTED = fileURLToPath(new URL('../../corpus/', import.meta.url))
const OUT = process.env['MICROGRAPH_CORPUS_OUT']
const HANDWRITTEN = new Set(['README.md', 'format/spec.jsonl'])

function filesUnder(directory: string): string[] {
  return readdirSync(directory).flatMap(name => {
    const path = join(directory, name)
    return statSync(path).isDirectory() ? filesUnder(path) : [relative(COMMITTED, path)]
  })
}

describe('the corpus generator', () => {
  it.runIf(OUT === undefined)('reproduces the committed corpus byte for byte', { timeout: 600_000 }, async () => {
    const files = await generatedCorpus()
    expect(filesUnder(COMMITTED).filter(path => !HANDWRITTEN.has(path)).sort()).toEqual([...files.keys()].sort())
    for (const [path, text] of files) {
      expect(text, path).toBe(readFileSync(join(COMMITTED, path), 'utf8'))
    }
  })

  it.runIf(OUT !== undefined)('writes the corpus', { timeout: 3_600_000 }, async () => {
    const scale = Number(process.env['MICROGRAPH_CORPUS_SCALE'] ?? '1')
    const seeds = Number(process.env['MICROGRAPH_CORPUS_SEEDS'] ?? String(CORPUS_SEEDS))
    const files = await generatedCorpus(scale, seeds)
    for (const [path, text] of files) {
      mkdirSync(dirname(join(OUT ?? '', path)), { recursive: true })
      writeFileSync(join(OUT ?? '', path), text)
    }
  })
})
