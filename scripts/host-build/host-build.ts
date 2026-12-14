import { execFileSync, spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { closeSync, mkdirSync, openSync, writeSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { Worker } from 'node:worker_threads'

import { microSBOMListFlags } from '@socketsecurity/micrograph/document'
import { MicroSBOMBuilder } from '@socketsecurity/micrograph/fact-builder'
import { defineMicroSBOMPredicates } from '@socketsecurity/micrograph/fact-predicates'
import { LockfileWorkspace, lockfileGraph } from '@socketsecurity/micrograph/lockfile'
import { MicroSBOMOverlays } from '@socketsecurity/micrograph/overlay'
import { MICRO_SBOM_OVERLAY_DECLARATIONS, defineGraphOverlayRegistry } from '@socketsecurity/micrograph/overlay-registry'
import { MicroSBOMStore } from '@socketsecurity/micrograph/store'

import { Scan, scanShape, walkGroup } from './host-graph.ts'

import type { LockfileMember, LockfileSubject, LockfileWritten } from '@socketsecurity/micrograph/lockfile'
import type { GraphOverlayValues } from '@socketsecurity/micrograph/overlay-registry'
import type { MicroSBOMDependency, MicroSBOMEntry, MicroSBOMProducer } from '@socketsecurity/micrograph/fact-builder'
import type { ScannedWorkspace } from './host-graph.ts'

export const HOST_REGISTRY = defineGraphOverlayRegistry({
  ...MICRO_SBOM_OVERLAY_DECLARATIONS,
  'example.scope': {
    subject: 'use',
    repeatable: false,
    value: { type: 'enum', values: ['build', 'development', 'optional', 'provided', 'runtime', 'test'] },
  },
  'example.registry': {
    subject: 'producerPackage',
    repeatable: false,
    value: { type: 'string' },
  },
  'example.advisory': {
    subject: 'producerPackage',
    repeatable: true,
    value: {
      type: 'object',
      properties: {
        id: { type: 'string' },
        severity: { type: 'enum', values: ['critical', 'high', 'low', 'medium'] },
        summary: { type: 'string' },
      },
      required: ['id', 'severity', 'summary'],
    },
  },
  'example.profile': {
    subject: 'group',
    repeatable: false,
    value: { type: 'string' },
  },
})

const SCOPES = ['build', 'development', 'optional', 'provided', 'runtime', 'test'] as const

export const HOST_PREDICATES = defineMicroSBOMPredicates({
  'example.scope': { context: ['workspace', 'word', 'group', 'dependency'], value: { type: 'enum', values: SCOPES } },
  'example.registry': { context: ['word'], value: { type: 'string' } },
  'example.advisory': {
    context: ['word'],
    value: {
      type: 'object',
      properties: {
        id: { type: 'string' },
        severity: { type: 'enum', values: ['critical', 'high', 'low', 'medium'] },
        summary: { type: 'string' },
      },
      required: ['id', 'severity', 'summary'],
    },
  },
  'example.profile': { context: ['workspace', 'word', 'group'], value: { type: 'string' } },
})

// Workspaces a facts run encodes at once.
const IN_FLIGHT = 4

const SEVERITIES = ['critical', 'high', 'low', 'medium'] as const

type HostValues = GraphOverlayValues<typeof HOST_REGISTRY>

export type HostMode = 'baseline' | 'record' | 'facts'

export type HostPhase = 'walk' | 'add' | 'overlays' | 'numbering' | 'write'

export type HostCounts = {
  producers: number
  workspaces: number
  members: number
  packages: number
  uses: number
  values: number
}

export type HostRun = {
  readonly mode: HostMode
  readonly counts: HostCounts
  // Milliseconds in each phase; generating the scan is in none.
  readonly ms: Partial<Record<HostPhase, number>>
  readonly bytes: number
  readonly digest: string
}

// What a walk does at each step: nothing but touch what the scanner holds, or record it too.
type Recorder = {
  workspace(producer: number, w: number, scanned: ScannedWorkspace): Promise<void>
  producer(p: number): Promise<void>
}

async function writtenTo(out: string | undefined, chunks: AsyncIterable<Uint8Array>): Promise<{ bytes: number; digest: string }> {
  const hash = createHash('sha256')
  const fd = out === undefined ? undefined : openSync(out, 'w')
  let bytes = 0
  try {
    for await (const chunk of chunks) {
      bytes += chunk.length
      hash.update(chunk)
      if (fd !== undefined) {
        writeSync(fd, chunk)
      }
    }
  } finally {
    if (fd !== undefined) {
      closeSync(fd)
    }
  }
  return { bytes, digest: hash.digest('hex') }
}

/** Walks the scan of about `targetBytes`, recording it through the builder in `record` mode, and writes the document to `out`. */
export async function hostBuild(
  mode: HostMode,
  targetBytes: number,
  seed: number,
  out: string | undefined,
  phase: (name: PeakPhase | 'done') => void = () => undefined,
): Promise<HostRun> {
  const scan = new Scan(scanShape(targetBytes, seed))
  const counts: HostCounts = { producers: 0, workspaces: 0, members: 0, packages: 0, uses: 0, values: 0 }
  const ms: Partial<Record<HostPhase, number>> = {}
  const timed = <T>(name: HostPhase, run: () => T): T => {
    const start = performance.now()
    try {
      return run()
    } finally {
      ms[name] = (ms[name] ?? 0) + performance.now() - start
    }
  }
  const timedAsync = async <T>(name: HostPhase, run: () => Promise<T>): Promise<T> => {
    const start = performance.now()
    try {
      return await run()
    } finally {
      ms[name] = (ms[name] ?? 0) + performance.now() - start
    }
  }
  let checksum = 0
  const seen = { marks: new Uint32Array(0), stamp: 0 }
  const marks = (size: number) => {
    if (seen.marks.length < size) {
      seen.marks = new Uint32Array(size * 2)
    }
    return seen.marks
  }
  const walkWorkspace = (scanned: ScannedWorkspace, visit: (member: number, group: number, node: number) => void) => {
    for (const pkg of scanned.packages) {
      checksum = (checksum + pkg.id.length + pkg.registry.length + pkg.line) | 0
    }
    for (const [j, member] of scanned.members.entries()) {
      checksum = (checksum + member.key.length + member.manifest.length + member.declared.length) | 0
      const seenNodes = marks(member.nodes.length)
      for (const [g, group] of member.groups.entries()) {
        walkGroup(member, group, seenNodes, ++seen.stamp, node => {
          counts.uses++
          visit(j, g, node)
        })
      }
    }
  }
  let recorder: Recorder
  let write: () => Promise<{ bytes: number; digest: string }>
  if (mode === 'baseline') {
    recorder = {
      async workspace(_, __, scanned) {
        timed('walk', () => walkWorkspace(scanned, (_j, _g, node) => {
          checksum = (checksum + node) | 0
        }))
      },
      async producer() {},
    }
    write = async () => ({ bytes: 0, digest: String(checksum) })
  } else if (mode === 'facts') {
    const b = new MicroSBOMBuilder(HOST_PREDICATES)
    const host = b.producer({ generatedBy: { name: 'example-advisories', version: '1.0.0' } })
    const advised = new Set<string>()
    const producers: MicroSBOMProducer[] = []
    const inFlight: Promise<void>[] = []
    const counted = () => {
      counts.values++
    }
    recorder = {
      async workspace(p, _, scanned) {
        await timedAsync('add', async () => {
          const about = scan.producer(p)
          const producer = (producers[p] ??= b.producer({
            tool: about.tool,
            source: about.source,
            run: about.run,
            generatedBy: { name: about.tool, version: about.version },
          }))
          const workspace = producer.workspace()
          b.state('environment', workspace, scanned.environment)
          counted()
          const members = scanned.members.map(member => workspace.member(member.key))
          const byKey = new Map(scanned.members.map((member, j) => [member.key, members[j]]))
          members[0]?.root()
          const entries: MicroSBOMEntry[][] = scanned.members.map((member, j) => {
            const handle = members[j]
            if (handle === undefined) {
              throw new Error(`No member ${j}`)
            }
            if (member.package !== undefined) {
              handle.memberPackage(scanned.packages[member.package]?.id ?? '')
            }
            b.state('definedAt', handle, { file: member.manifest })
            counted()
            const nodes: MicroSBOMDependency[] = member.nodes.map(node => {
              if ('package' in node) {
                const entry = workspace.dependency(scanned.packages[node.package]?.id ?? '')
                if (node.unresolved) {
                  entry.unresolved()
                }
                if (node.incomplete) {
                  entry.incomplete()
                }
                return entry
              }
              const other = byKey.get(node.member)
              if (other === undefined) {
                throw new Error(`No member ${node.member}`)
              }
              return workspace.module(other)
            })
            for (const [at, node] of member.nodes.entries()) {
              nodes[at]?.dependsOn(...node.dependsOn.flatMap(target => nodes[target] ?? []))
            }
            for (const scannedGroup of member.groups) {
              const group = handle.group(scannedGroup.name)
              group.direct(...scannedGroup.direct.flatMap(node => nodes[node] ?? []))
              if (scannedGroup.unresolved) {
                group.unresolved()
              }
              if (scannedGroup.incomplete) {
                group.incomplete()
              }
              b.state('example.scope', group, scannedGroup.scope)
              counted()
              if (scannedGroup.profile !== undefined) {
                b.state('example.profile', group, scannedGroup.profile)
                counted()
              }
            }
            for (const [node, line] of member.declared) {
              const entry = nodes[node]
              if (entry !== undefined) {
                b.state('declaredAt', handle.dependency(entry), { file: member.manifest, start: line, end: line })
                counted()
              }
            }
            return nodes
          })
          const registries = new Set<string>()
          let last = -1
          const written = new Set<number>()
          walkWorkspace(scanned, (j, _g, node) => {
            const found = scanned.members[j]?.nodes[node]
            if (found === undefined || !('package' in found)) {
              return
            }
            if (j !== last) {
              last = j
              written.clear()
            }
            const pkg = scanned.packages[found.package]
            const entry = entries[j]?.[node]
            const member = members[j]
            if (pkg === undefined || entry === undefined || member === undefined) {
              return
            }
            if (scanned.lockfile !== undefined && !written.has(node)) {
              written.add(node)
              b.state('writtenAt', member.dependency(entry), { file: scanned.lockfile, start: pkg.line, end: pkg.line + 5 })
              counted()
            }
            if (!registries.has(pkg.id)) {
              registries.add(pkg.id)
              b.state('example.registry', producer.package(pkg.id), pkg.registry)
              counted()
            }
            if (!advised.has(pkg.id)) {
              advised.add(pkg.id)
              for (const advisory of pkg.advisories) {
                b.state('example.advisory', host.package(pkg.id), { id: advisory, severity: SEVERITIES[advisory.length % 4] ?? 'low', summary: `A flaw in ${pkg.id}` })
                counted()
              }
            }
          })
          const committed = workspace.commit()
          // Handled now, so a commit failing while an earlier one is awaited ends the run through its own await.
          committed.catch(() => undefined)
          inFlight.push(committed)
          if (inFlight.length >= IN_FLIGHT) {
            await inFlight.shift()
          }
        })
      },
      async producer() {},
    }
    write = async () => {
      phase('numbering')
      const document = await timedAsync('numbering', async () => {
        await Promise.all(inFlight)
        return b.finish()
      })
      phase('write')
      return timedAsync('write', () => writtenTo(out, document.pieces()))
    }
  } else {
    const store = new MicroSBOMStore((id: string) => id)
    const overlays = new MicroSBOMOverlays(store, HOST_REGISTRY)
    const set = <Name extends keyof HostValues & string>(name: Name, path: readonly number[], value: HostValues[Name]) => {
      overlays.set(name, path, value)
      counts.values++
    }
    let pending: { scanned: ScannedWorkspace; packages: Int32Array; added: LockfileMember[]; written: LockfileWritten }[] = []
    recorder = {
      async workspace(_, __, scanned) {
        const written = await timedAsync('add', async () => {
          const packages = new Int32Array(scanned.packages.length)
          for (const [at, pkg] of scanned.packages.entries()) {
            packages[at] = store.add({ kind: 'package', id: pkg.id })
          }
          const lockfile = new LockfileWorkspace(store)
          const added: LockfileMember[] = []
          for (const member of scanned.members) {
            const subjects: LockfileSubject[] = member.nodes.map(node =>
              'package' in node ? { package: packages[node.package] ?? -1, ...microSBOMListFlags(node) } : { member: node.member },
            )
            const graph = lockfileGraph(subjects, member.nodes.map(node => node.dependsOn))
            const groups = member.groups.map(({ name, direct, unresolved, incomplete }) => ({ name, direct, ...microSBOMListFlags({ unresolved, incomplete }) }))
            const input = member.package === undefined ? { key: member.key, groups } : { key: member.key, package: packages[member.package] ?? -1, groups }
            added.push(await lockfile.addMember(input, graph, member.declared.map(([node]) => node), Array.from(member.nodes.keys())))
          }
          return { packages, added, written: await lockfile.commit(scanned.members[0]?.key ?? '') }
        })
        pending.push({ scanned, ...written })
      },
      async producer(p) {
        const scanned = scan.producer(p)
        const producer = await timedAsync('add', async () =>
          store.add({ kind: 'producer', tool: scanned.tool, source: scanned.source, run: scanned.run, workspaces: pending.map(({ written }) => written.workspace) }),
        )
        timed('overlays', () => overlays.atomically(() => {
          set('producer', [producer], { name: scanned.tool, version: scanned.version })
          const registries = new Map<number, string>()
          for (const { scanned: workspace, packages, added, written } of pending) {
            const ws = written.workspace
            set('environment', [producer, ws], workspace.environment)
            for (const [j, scannedMember] of workspace.members.entries()) {
              const member = written.members[j] ?? -1
              set('definedAt', [producer, ws, member], { file: scannedMember.manifest })
              for (const [k, { profile }] of scannedMember.groups.entries()) {
                if (profile !== undefined) {
                  set('example.profile', [producer, ws, member, written.groups[j]?.[k] ?? -1], profile)
                }
              }
              for (const [k, [, line]] of scannedMember.declared.entries()) {
                for (const id of new Set(added[j]?.declarations[k] ?? [])) {
                  set('declarations', [producer, ws, member, written.dependency(id)], { file: scannedMember.manifest, start: line, end: line })
                }
              }
            }
            const memberWritten = new Set<number>()
            let last = -1
            walkWorkspace(workspace, (j, g, node) => {
              const member = written.members[j] ?? -1
              const scannedMember = workspace.members[j]
              const use = added[j]?.uses[g]?.[node] ?? -1
              if (!scannedMember || use < 0) {
                return
              }
              if (j !== last) {
                last = j
                memberWritten.clear()
              }
              const dependency = written.dependency(use)
              const group = written.groups[j]?.[g] ?? -1
              set('example.scope', [producer, ws, member, group, dependency], scannedMember.groups[g]?.scope ?? 'runtime')
              const found = scannedMember.nodes[node]
              if (found && 'package' in found) {
                const pkg = workspace.packages[found.package]
                const packageNode = packages[found.package] ?? -1
                if (pkg && workspace.lockfile && !memberWritten.has(dependency)) {
                  memberWritten.add(dependency)
                  set('writtenAt', [producer, ws, member, dependency], { file: workspace.lockfile, start: pkg.line, end: pkg.line + 5 })
                }
                if (pkg && !registries.has(packageNode)) {
                  registries.set(packageNode, pkg.registry)
                  for (const advisory of pkg.advisories) {
                    set('example.advisory', [producer, packageNode], { id: advisory, severity: SEVERITIES[advisory.length % 4] ?? 'low', summary: `A flaw in ${pkg.id}` })
                  }
                }
              }
            })
          }
          for (const [pkg, registry] of registries) {
            set('example.registry', [producer, pkg], registry)
          }
        }))
        pending = []
      },
    }
    write = async () => {
      phase('numbering')
      await timedAsync('numbering', () => store.numbering())
      phase('write')
      async function* chunks(): AsyncGenerator<Uint8Array> {
        for await (const chunk of overlays.chunks(1 << 20)) {
          yield Buffer.from(chunk, 'utf8')
        }
      }
      return timedAsync('write', () => writtenTo(out, chunks()))
    }
  }
  phase(mode === 'baseline' ? 'walk' : 'build')
  for (let p = 0; p < scan.shape.producers; p++) {
    const { workspaces } = scan.producer(p)
    for (let w = 0; w < workspaces; w++) {
      const scanned = scan.workspace(p, w)
      counts.workspaces++
      counts.members += scanned.members.length
      counts.packages += scanned.packages.length
      await recorder.workspace(p, w, scanned)
    }
    await recorder.producer(p)
    counts.producers++
  }
  const { bytes, digest } = await write()
  phase('done')
  return { mode, counts, ms, bytes, digest }
}

function parseSize(text: string): number {
  const match = /^(\d+(?:\.\d+)?)\s*(B|KB|MB|GB)?$/i.exec(text)
  if (!match) {
    throw new Error(`No size ${text}: give bytes, or KB, MB or GB`)
  }
  const scale = { B: 1, KB: 1e3, MB: 1e6, GB: 1e9 }[(match[2] ?? 'B').toUpperCase()] ?? 1
  return Math.round(Number(match[1]) * scale)
}

// Samples RSS from its own thread, so a phase that blocks the main thread is still seen.
const SAMPLER = `
const { workerData } = require('node:worker_threads')
const shared = new Int32Array(workerData)
setInterval(() => {
  const kb = Math.ceil(process.memoryUsage.rss() / 1024)
  if (kb > Atomics.load(shared, 0)) Atomics.store(shared, 0, kb)
}, 5)
`

type PeakPhase = 'walk' | 'build' | 'numbering' | 'write'

type Memory = { peakMb: Partial<Record<PeakPhase, number>>; heldMb: number; startMb: number }

async function measured(mode: HostMode, size: number, seed: number, out: string | undefined): Promise<HostRun & Memory> {
  const shared = new Int32Array(new SharedArrayBuffer(4))
  new Worker(SAMPLER, { eval: true, workerData: shared.buffer }).unref()
  const rss = () => process.memoryUsage.rss() / 1048576
  // RSS keeps pages freed lazily; the footprint, where the system gives one, does not.
  const settled = () => {
    globalThis.gc?.()
    if (process.platform === 'darwin') {
      const found = /Footprint: ([\d.]+) (KB|MB|GB)/.exec(execFileSync('/usr/bin/footprint', [String(process.pid)], { encoding: 'utf8' }))
      if (found) {
        return Number(found[1]) * ({ KB: 1 / 1024, MB: 1, GB: 1024 }[found[2] ?? 'MB'] ?? 1)
      }
    }
    return rss()
  }
  const startMb = settled()
  const peakMb: Partial<Record<PeakPhase, number>> = {}
  let current: PeakPhase | undefined
  let heldMb = 0
  const close = () => {
    if (current) {
      peakMb[current] = Math.max(Atomics.load(shared, 0) / 1024, rss())
    }
  }
  const run = await hostBuild(mode, size, seed, out, name => {
    close()
    if (name === 'numbering' || (name === 'done' && mode === 'baseline')) {
      heldMb = settled() - startMb
    }
    Atomics.store(shared, 0, Math.ceil(rss() * 1024))
    current = name === 'done' ? undefined : name
  })
  return { ...run, peakMb, heldMb, startMb }
}

type Measured = HostRun & Memory

function isMeasured(value: unknown): value is Measured {
  return typeof value === 'object' && value !== null && 'mode' in value && 'counts' in value && 'ms' in value && 'peakMb' in value && 'heldMb' in value
}

const FLAGS = new Set(['size', 'seed', 'out', 'mode'])

async function main(argv: readonly string[]): Promise<void> {
  const args = new Map<string, string>()
  for (let at = 0; at < argv.length; at += 2) {
    const name = argv[at]?.replace(/^--/, '') ?? ''
    const value = argv[at + 1]
    if (!FLAGS.has(name) || value === undefined) {
      throw new Error(`Usage: host-build.ts --size 10MB [--seed 1] [--mode baseline|record|facts|both] [--out dir]`)
    }
    args.set(name, value)
  }
  const sizeText = args.get('size') ?? '10MB'
  const size = parseSize(sizeText)
  const seed = Number(args.get('seed') ?? 1)
  // The generator mixes the seed as a 32-bit integer.
  if (!Number.isInteger(seed) || seed < 0 || seed > 0xffff_ffff) {
    throw new Error(`--seed takes an integer from 0 to 2^32 - 1, not ${args.get('seed')}`)
  }
  const dir = args.get('out') ?? join(tmpdir(), 'micrograph-host-build')
  const mode = args.get('mode') ?? 'both'
  if (mode === 'baseline' || mode === 'record' || mode === 'facts') {
    mkdirSync(dir, { recursive: true })
    const run = await measured(mode, size, seed, mode !== 'baseline' ? join(dir, `host-${sizeText}-s${seed}${mode === 'facts' ? '-facts' : ''}.json`) : undefined)
    process.stdout.write(`${JSON.stringify(run)}\n`)
    return
  }
  const runs: Measured[] = []
  for (const each of ['baseline', 'record']) {
    const child = spawnSync(process.execPath, ['--expose-gc', fileURLToPath(import.meta.url), ...argv, '--mode', each], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'], maxBuffer: 1 << 24 })
    if (child.status !== 0) {
      throw new Error(`The ${each} run failed`)
    }
    const run: unknown = JSON.parse(child.stdout)
    if (!isMeasured(run)) {
      throw new Error(`The ${each} run gave no measurements`)
    }
    runs.push(run)
  }
  const [baseline, record] = runs
  if (!baseline || !record) {
    return
  }
  const fixed = (value: number | undefined) => (value === undefined ? '' : value.toFixed(0))
  const walk = baseline.ms.walk ?? 0
  const phases: HostPhase[] = ['add', 'overlays', 'numbering', 'write']
  const total = phases.reduce((sum, name) => sum + (record.ms[name] ?? 0), 0)
  process.stdout.write(
    [
      `${sizeText} seed ${seed}: ${(record.bytes / 1e6).toFixed(1)} MB written, digest ${record.digest.slice(0, 16)}`,
      `counts ${JSON.stringify(record.counts)}`,
      `| run | phase | ms | peak RSS MB |`,
      `|---|---|---|---|`,
      `| baseline | walk | ${fixed(walk)} | ${fixed(baseline.peakMb.walk)} |`,
      ...phases.map(name => `| record | ${name} | ${fixed(record.ms[name])} | ${fixed(record.peakMb[name === 'add' || name === 'overlays' ? 'build' : name])} |`),
      `record ${fixed(total)} ms against a ${fixed(walk)} ms walk; held after build ${fixed(record.heldMb)} MB (baseline ${fixed(baseline.heldMb)} MB); start ${fixed(record.startMb)} MB`,
      '',
    ].join('\n'),
  )
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  await main(process.argv.slice(2))
}
