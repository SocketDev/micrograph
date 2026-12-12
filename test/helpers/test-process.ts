import { execFile } from 'node:child_process'
import { fileURLToPath } from 'node:url'

export const ENGINE = fileURLToPath(new URL('../../target/micrograph-native.node', import.meta.url))

export type Exit = { code: number | string | null; signal: string | null; stdout: string; stderr: string }

/** `script` in a Node process of its own, so a hang or crash fails the test, not the runner. */
export function nodeScript(script: string, ...args: string[]): Promise<Exit> {
  return new Promise(resolve => {
    execFile(
      process.execPath,
      ['-e', script, ...args],
      { encoding: 'utf8', timeout: 20_000 },
      (error, stdout, stderr) =>
        resolve({ code: error ? (error.code ?? null) : 0, signal: error?.signal ?? null, stdout, stderr }),
    )
  })
}
