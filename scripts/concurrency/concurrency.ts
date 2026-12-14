import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { copyFileSync, createWriteStream, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { pipeline } from 'node:stream/promises'
import { fileURLToPath } from 'node:url'

import { MICRO_SBOM_SPEC } from '@socketsecurity/micrograph/document'
import { exportMicroSBOM } from '@socketsecurity/micrograph/micro-sbom-export'
import { MicroSBOMOverlays } from '@socketsecurity/micrograph/overlay'
import { graphDeclarationRecords } from '@socketsecurity/micrograph/overlay-declarations'
import { graphOverlayNames } from '@socketsecurity/micrograph/overlay-registry'
import { SOCKET_UNRESOLVED_OVERLAYS } from '@socketsecurity/micrograph/socket-overlays'

import { STRESS_REGISTRY, buildStressGraph, stressShape, stressTargets } from '../stress/stress-graph.js'
import { STRESS_EXPLAINED, stressOverlayQueries, stressQueries } from '../stress/stress-queries.js'

import type { GraphOverlaySpec } from '@socketsecurity/micrograph/overlay-registry'

export type Prepared = { readonly bytes: number; readonly digest: string; readonly queries: readonly string[] }

type Listed = { readonly name: string; readonly starts: number[]; readonly paths: number[]; readonly texts: string[] }

const identity = (id: string) => id

export async function prepareConcurrency(dir: string, size: number, seed: number): Promise<Prepared> {
  mkdirSync(dir, { recursive: true })
  const shape = stressShape(size, seed, 'all')
  const built = (await buildStressGraph(shape)).overlays
  const path = join(dir, 'doc.json')
  try {
    await pipeline(exportMicroSBOM(built, { encoding: 'micrograph', size: 1 << 20 }), createWriteStream(path))
  } finally {
    built.close()
  }
  const bytes = readFileSync(path)
  const overlays = await MicroSBOMOverlays.load(bytes, identity, STRESS_REGISTRY)
  const listed: Listed[] = []
  const declared: [string, GraphOverlaySpec<unknown>][] = []
  try {
    for (const name of overlays.names) {
      const values: Listed = { name, starts: [0], paths: [], texts: [] }
      await overlays.forEachText(name, (positions, text) => {
        values.paths.push(...positions)
        values.starts.push(values.paths.length)
        values.texts.push(text)
      })
      listed.push(values)
    }
    for (const name of graphOverlayNames(STRESS_REGISTRY)) {
      const spec = overlays.specOf(name)
      if (spec !== undefined) {
        declared.push([name, spec])
      }
    }
  } finally {
    overlays.close()
  }
  const queries = [...stressQueries(STRESS_EXPLAINED), ...stressOverlayQueries()]
  copyFileSync(join(process.cwd(), 'src/format/micro-sbom-spec.json'), join(dir, 'spec.json'))
  writeFileSync(join(dir, 'overlays.json'), JSON.stringify(listed))
  writeFileSync(join(dir, 'declarations.json'), graphDeclarationRecords(MICRO_SBOM_SPEC, declared))
  writeFileSync(
    join(dir, 'queries.json'),
    JSON.stringify({ params: stressTargets(shape), queries: queries.map(({ name, expr }) => ({ name, node: expr.node })) }),
  )
  return { bytes: bytes.length, digest: createHash('sha256').update(bytes).digest('hex'), queries: queries.map(query => query.name) }
}

function parseSize(text: string): number {
  const match = /^(\d+(?:\.\d+)?)\s*(B|KB|MB|GB)?$/i.exec(text)
  if (!match) {
    throw new Error(`No size ${text}: give bytes, or KB, MB or GB`)
  }
  const scale = { B: 1, KB: 1e3, MB: 1e6, GB: 1e9 }[(match[2] ?? 'B').toUpperCase()] ?? 1
  return Math.round(Number(match[1]) * scale)
}

const FLAGS = new Set(['size', 'seed', 'out', 'clients', 'rounds', 'stages', 'memory-mb'])
const STAGES = new Set(['prepare', 'one', 'free', 'many'])
const USAGE =
  'Usage: concurrency.ts [--size 30MB] [--seed 1] [--out dir] [--clients 1,2,4,8] [--rounds 3] [--stages prepare,one,free,many] [--memory-mb mb]'

async function main(argv: readonly string[]): Promise<void> {
  const given = argv.filter(arg => arg !== '--')
  const args = new Map<string, string>()
  for (let at = 0; at < given.length; at += 2) {
    const name = given[at]?.replace(/^--/, '') ?? ''
    const value = given[at + 1]
    if (!FLAGS.has(name) || value === undefined) {
      throw new Error(USAGE)
    }
    args.set(name, value)
  }
  const size = parseSize(args.get('size') ?? '30MB')
  const seed = Number(args.get('seed') ?? 1)
  // The generator mixes the seed as a 32-bit integer.
  if (!Number.isInteger(seed) || seed < 0 || seed > 0xffff_ffff) {
    throw new Error(`--seed takes an integer from 0 to 2^32 - 1, not ${args.get('seed')}`)
  }
  const dir = args.get('out') ?? join(tmpdir(), 'micrograph-concurrency')
  const stages = (args.get('stages') ?? 'prepare,one,free,many').split(',')
  if (!stages.every(stage => STAGES.has(stage))) {
    throw new Error(USAGE)
  }
  if (!stages.includes('prepare') && (args.has('size') || args.has('seed'))) {
    throw new Error('--size and --seed shape the document prepare writes; without prepare the bench reads the one in --out')
  }
  if (stages.includes('prepare')) {
    const { bytes, digest, queries } = await prepareConcurrency(dir, size, seed)
    process.stdout.write(`${dir}: ${bytes} bytes, sha256 ${digest}, ${queries.length} queries\n`)
  }
  const memory = args.get('memory-mb')
  const env = {
    ...process.env,
    HOST_MARKS: SOCKET_UNRESOLVED_OVERLAYS.join(','),
    ...(memory === undefined ? {} : { MEMORY_LIMIT_MB: memory }),
  }
  for (const mode of ['one', 'free', 'many'].filter(mode => stages.includes(mode))) {
    const bench = spawnSync(
      'cargo',
      ['run', '--release', '--quiet', '-p', 'micrograph-bench', '--', dir, 'concurrent', mode, args.get('clients') ?? '1,2,4,8', args.get('rounds') ?? '3'],
      { stdio: 'inherit', env },
    )
    if (bench.status !== 0) {
      const cause = bench.error?.message ?? (bench.signal ? `killed by ${bench.signal}` : `exit ${bench.status}`)
      throw new Error(`The bench failed on ${mode}: ${cause}`)
    }
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  await main(process.argv.slice(2))
}
