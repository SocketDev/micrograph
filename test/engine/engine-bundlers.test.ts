import { execFile, spawn } from 'node:child_process'
import { once } from 'node:events'
import { copyFileSync, cpSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'

import { build } from 'esbuild'
import webpack from 'webpack'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'

import { GRAPH_QUERY_NATIVE_VERSION } from '../../src/query/graph-query-native.js'

import type { Configuration } from 'webpack'

const ROOT = fileURLToPath(new URL('../..', import.meta.url))
const TSC = join(dirname(createRequire(import.meta.url).resolve('typescript/package.json')), 'bin', 'tsc')
const NEXT = join(ROOT, 'node_modules', 'next', 'dist', 'bin', 'next')
const NEXT_ENV = { ...process.env, NEXT_TELEMETRY_DISABLED: '1' }
const TIMEOUT = 300_000
const EXTENSION = { esm: 'mjs', cjs: 'cjs' } as const

const run = promisify(execFile)

const CONSUMER: Record<string, string> = {
  'package.json': '{"name":"consumer","private":true,"type":"module"}\n',
  'server.js': `import { engine } from '@socketsecurity/micrograph/engine'\nconsole.log(engine().version())\n`,
  'app/layout.js': 'export default function Layout({ children }) { return children }\n',
  'app/probe/route.js': `import { engine } from '@socketsecurity/micrograph/engine'
export const dynamic = 'force-dynamic'
export function GET() { return new Response(engine().version()) }
`,
}

type Layout = 'installed' | 'linked'

let work = ''

const appOf = (layout: Layout) => join(work, layout)

async function stagePackage(): Promise<string> {
  const pkg = join(work, 'micrograph')
  mkdirSync(join(pkg, 'target'), { recursive: true })
  copyFileSync(join(ROOT, 'package.json'), join(pkg, 'package.json'))
  copyFileSync(join(ROOT, 'target', 'micrograph-native.node'), join(pkg, 'target', 'micrograph-native.node'))
  await run(process.execPath, [
    TSC,
    '-p', join(ROOT, 'tsconfig.json'),
    '--outDir', join(pkg, 'dist'),
    '--composite', 'false',
    '--incremental', 'false',
    '--declaration', 'false',
  ])
  return pkg
}

function stageConsumer(layout: Layout, pkg: string): void {
  const app = appOf(layout)
  for (const [file, text] of Object.entries(CONSUMER)) {
    mkdirSync(dirname(join(app, file)), { recursive: true })
    writeFileSync(join(app, file), text)
  }
  const installed = join(app, 'node_modules', '@socketsecurity', 'micrograph')
  mkdirSync(dirname(installed), { recursive: true })
  if (layout === 'linked') {
    symlinkSync(pkg, installed, 'junction')
  } else {
    cpSync(pkg, installed, { recursive: true })
  }
}

async function printed(cwd: string, script: string): Promise<string> {
  const { stdout } = await run(process.execPath, [script], { cwd })
  return stdout.trim()
}

function webpackConfig(app: string, out: string, format: 'esm' | 'cjs'): Configuration {
  const common: Configuration = { mode: 'production', target: 'node', context: app, entry: './server.js' }
  const output = { path: out, filename: `server.${EXTENSION[format]}` }
  return format === 'esm'
    ? {
        ...common,
        experiments: { outputModule: true },
        output: { ...output, module: true, chunkFormat: 'module', library: { type: 'module' } },
      }
    : { ...common, output: { ...output, chunkFormat: 'commonjs' } }
}

function webpackBundle(config: Configuration): Promise<string[]> {
  return new Promise((resolve, reject) => {
    webpack(config, (error, stats) => {
      if (error !== null) {
        reject(error)
      } else if (stats === undefined || stats.hasErrors()) {
        reject(new Error(stats?.toString('errors-only') ?? 'webpack gave no stats'))
      } else {
        resolve(stats.toJson({ all: false, warnings: true }).warnings?.map((warning) => warning.message) ?? [])
      }
    })
  })
}

async function served(app: string, args: string[]): Promise<string> {
  const server = spawn(process.execPath, [NEXT, ...args, '-p', '0'], {
    cwd: app,
    env: NEXT_ENV,
    stdio: ['ignore', 'pipe', 'pipe'],
  })
  let log = ''
  server.stderr.on('data', (chunk: Buffer) => (log += chunk.toString()))
  try {
    const url = await new Promise<string>((resolve, reject) => {
      server.stdout.on('data', (chunk: Buffer) => {
        log += chunk.toString()
        const local = /Local:\s+(\S+)/.exec(log)?.[1]
        if (local !== undefined && log.includes('Ready')) {
          resolve(local)
        }
      })
      server.once('exit', (code) => reject(new Error(`next exited with ${code}\n${log}`)))
    })
    const response = await fetch(`${url}/probe`)
    const body = await response.text()
    return response.ok ? body : `${response.status}\n${log}`
  } finally {
    if (server.exitCode === null && server.signalCode === null) {
      server.kill()
      await once(server, 'exit')
    }
  }
}

beforeAll(async () => {
  // Inside the checkout, so Next's project root holds the dependencies it resolves.
  work = mkdtempSync(join(ROOT, 'target', 'bundlers-'))
  const pkg = await stagePackage()
  stageConsumer('installed', pkg)
  stageConsumer('linked', pkg)
}, TIMEOUT)

afterAll(() => {
  if (work !== '') {
    rmSync(work, { recursive: true, force: true })
  }
})

describe.each<Layout>(['installed', 'linked'])('a consumer with the package %s', (layout) => {
  it('loads the engine unbundled', async () => {
    expect(await printed(appOf(layout), 'server.js')).toBe(GRAPH_QUERY_NATIVE_VERSION)
  })

  it.each(['esm', 'cjs'] as const)('loads the engine bundled by esbuild to %s', async (format) => {
    const app = appOf(layout)
    const bundle = join(app, `esbuild-${format}`, `server.${EXTENSION[format]}`)
    await build({ entryPoints: [join(app, 'server.js')], bundle: true, platform: 'node', format, outfile: bundle, logLevel: 'silent' })
    expect(await printed(app, bundle)).toBe(GRAPH_QUERY_NATIVE_VERSION)
    expect(await printed(tmpdir(), bundle)).toBe(GRAPH_QUERY_NATIVE_VERSION)
  }, TIMEOUT)

  it.each(['esm', 'cjs'] as const)('loads the engine bundled by webpack to %s', async (format) => {
    const app = appOf(layout)
    const out = join(app, `webpack-${format}`)
    expect(await webpackBundle(webpackConfig(app, out, format))).toEqual([])
    expect(await printed(app, join(out, `server.${EXTENSION[format]}`))).toBe(GRAPH_QUERY_NATIVE_VERSION)
  }, TIMEOUT)

  describe.each([
    ['Turbopack', []],
    ['webpack', ['--webpack']],
  ])('Next with %s', (_, flags) => {
    it('loads the engine in dev', async () => {
      expect(await served(appOf(layout), ['dev', ...flags])).toBe(GRAPH_QUERY_NATIVE_VERSION)
    }, TIMEOUT)

    it('loads the engine in a build', async () => {
      const app = appOf(layout)
      await run(process.execPath, [NEXT, 'build', ...flags], { cwd: app, env: NEXT_ENV })
      expect(await served(app, ['start'])).toBe(GRAPH_QUERY_NATIVE_VERSION)
    }, TIMEOUT)
  })
})
