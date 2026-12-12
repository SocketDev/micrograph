import { execFileSync } from 'node:child_process'
import { mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

import type { TestProject } from 'vitest/node'

declare module 'vitest' {
  export interface ProvidedContext {
    isolationWorker: string
  }
}

const SOURCES = fileURLToPath(new URL('..', import.meta.url))
const WORKER = fileURLToPath(new URL('./test-isolation-worker.ts', import.meta.url))
const TARGET = fileURLToPath(new URL('../../target', import.meta.url))

// Node 24's V8 can abort a process that runs WebAssembly (nodejs/node#66366,
// nodejs/node#67556); type stripping uses it, so workers run compiled scripts.
export default function setup(project: TestProject): () => void {
  const out = mkdtempSync(join(tmpdir(), 'micrograph-isolation-'))
  const remove = () => rmSync(out, { recursive: true, force: true })
  try {
    writeFileSync(join(out, 'package.json'), '{"type":"module"}\n')
    // The scripts find the engine where the package keeps it, beside their folder.
    symlinkSync(TARGET, join(out, 'target'), 'junction')
    const typescript = createRequire(import.meta.url).resolve('typescript/package.json')
    execFileSync(
      process.execPath,
      [
        join(dirname(typescript), 'bin', 'tsc'),
        '--ignoreConfig',
        '--noCheck',
        '--module', 'nodenext',
        '--target', 'esnext',
        '--resolveJsonModule',
        '--rootDir', SOURCES,
        '--outDir', join(out, 'src'),
        WORKER,
      ],
      { stdio: 'inherit' },
    )
  } catch (error) {
    remove()
    throw error
  }
  project.provide(
    'isolationWorker',
    pathToFileURL(join(out, 'src', 'testing', 'test-isolation-worker.js')).href,
  )
  return remove
}
