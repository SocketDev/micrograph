import { execFile } from 'node:child_process'
import { readFileSync, readdirSync } from 'node:fs'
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

async function reported(): Promise<string[]> {
  const output = await promisify(execFile)(
    TSC,
    ['-p', `${FIXTURES}tsconfig.json`, '--noEmit', '--pretty', 'false'],
    { cwd: ROOT, encoding: 'utf8' },
  ).then(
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
