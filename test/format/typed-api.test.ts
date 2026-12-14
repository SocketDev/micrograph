import { execFile } from 'node:child_process'
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'

import { expect, it } from 'vitest'

const FIXTURES = fileURLToPath(new URL('../../type-fixtures/', import.meta.url))
const ROOT = fileURLToPath(new URL('../..', import.meta.url))
const TSC = fileURLToPath(new URL('../../node_modules/.bin/tsc', import.meta.url))

// Each line a fixture marks `// error TS<code>` fails with that error, and
// no other line fails.
function expected(): string[] {
  return readdirSync(FIXTURES)
    .filter(file => file.endsWith('.ts'))
    .flatMap(file =>
      readFileSync(`${FIXTURES}${file}`, 'utf8')
        .split('\n')
        .flatMap((line, at) =>
          [...line.matchAll(/\/\/ error ((?:TS\d+ ?)+)$/g)].flatMap(match =>
            (match[1] ?? '')
              .trim()
              .split(' ')
              .map(code => `${file}:${at + 1} ${code}`),
          ),
        ),
    )
    .sort()
}

// The package's subpaths as their sources, as vitest.config.ts maps them, so
// the fixtures need no build.
function sourcePaths(): Record<string, string[]> {
  const { exports }: { exports: Record<string, { default: string }> } = JSON.parse(
    readFileSync(`${ROOT}/package.json`, 'utf8'),
  )
  return Object.fromEntries(
    Object.entries(exports).map(([subpath, entry]) => [
      `@socketsecurity/micrograph${subpath.slice(1)}`,
      [join(ROOT, entry.default.replace(/^\.\/dist\//, 'src/').replace(/\.js$/, '.ts'))],
    ]),
  )
}

async function reported(): Promise<string[]> {
  const at = mkdtempSync(join(tmpdir(), 'typed-api-'))
  const config = join(at, 'tsconfig.json')
  writeFileSync(
    config,
    JSON.stringify({
      extends: `${FIXTURES}tsconfig.json`,
      compilerOptions: { paths: sourcePaths(), typeRoots: [join(ROOT, 'node_modules/@types')] },
      include: [`${FIXTURES}*.ts`],
    }),
  )
  const output = await promisify(execFile)(
    TSC,
    ['-p', config, '--noEmit', '--pretty', 'false'],
    { cwd: ROOT, encoding: 'utf8' },
  ).finally(() => rmSync(at, { recursive: true, force: true })).then(
    ({ stdout }) => stdout,
    (error: unknown) =>
      typeof error === 'object' && error !== null && 'stdout' in error
        ? String(error.stdout)
        : '',
  )
  return [
    ...output.matchAll(/^type-fixtures\/(\S+)\((\d+),\d+\): error (TS\d+)/gm),
  ]
    .map(([, file, line, code]) => `${file}:${line} ${code}`)
    .sort()
}

it('refuses what the specs forbid, and only that', async () => {
  const marked = expected()
  expect(marked.length).toBeGreaterThan(0)
  expect(await reported()).toEqual(marked)
}, 60_000)
