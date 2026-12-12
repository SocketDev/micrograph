import { createHash } from 'node:crypto'
import { readFile } from 'node:fs/promises'
import { createServer } from 'node:http'
import { basename } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseArgs, promisify } from 'node:util'
import { brotliCompress } from 'node:zlib'

import { MICRO_SBOM_SPEC, isObject } from '@socketsecurity/micrograph/document'
import { GraphQueryEngine, Q } from '@socketsecurity/micrograph/graph-query'
import { LockfileWorkspace, lockfileGraph } from '@socketsecurity/micrograph/lockfile'
import { exportMicroSBOM } from '@socketsecurity/micrograph/micro-sbom-export'
import { importMicroSBOM } from '@socketsecurity/micrograph/micro-sbom-import'
import { MicroSBOMOverlays } from '@socketsecurity/micrograph/overlay'
import { MICRO_SBOM_OVERLAY_DECLARATIONS, defineGraphOverlayRegistry } from '@socketsecurity/micrograph/overlay-registry'
import { MicroSBOMStore, microSBOMNodesOf } from '@socketsecurity/micrograph/store'

import type { AddressInfo } from 'node:net'
import type { IncomingMessage, ServerResponse } from 'node:http'
import type {
  GraphChain,
  GraphPathCount,
  GraphQueryFailure,
  GraphQueryPlan,
  GraphQueryStats,
  GraphQueryValue,
  GraphListOptions,
  QueryExpr,
  GraphQuerySort,
} from '@socketsecurity/micrograph/graph-query'
import type { LockfileSubject } from '@socketsecurity/micrograph/lockfile'
import type { MicroSBOMNodeInput } from '@socketsecurity/micrograph/store'

export const DEVELOPMENT = 'example.development'

export const REGISTRY = defineGraphOverlayRegistry({
  ...MICRO_SBOM_OVERLAY_DECLARATIONS,
  [DEVELOPMENT]: {
    subject: 'group',
    repeatable: false,
    value: { type: 'true' },
  },
})

function at<T>(list: readonly T[], index: number): T {
  const found = list[index]
  if (found === undefined) {
    throw new RangeError(`No entry ${index} of ${list.length}`)
  }
  return found
}

function got<K, V>(map: ReadonlyMap<K, V>, key: K): V {
  const found = map.get(key)
  if (found === undefined) {
    throw new RangeError(`No entry ${String(key)}`)
  }
  return found
}

type Random = (below: number) => number

function randomOf(seed: number): Random {
  let state = seed
  return below => {
    state = (state + 0x6d2b79f5) | 0
    let mixed = Math.imul(state ^ (state >>> 15), 1 | state)
    mixed ^= mixed + Math.imul(mixed ^ (mixed >>> 7), 61 | mixed)
    return ((mixed ^ (mixed >>> 14)) >>> 0) % below
  }
}

const STEMS = ['glob', 'path', 'parse', 'stream', 'color', 'yaml', 'json', 'http', 'cache', 'queue', 'event', 'date', 'semver', 'chalk', 'debug', 'mime', 'zlib', 'tar', 'crypto', 'uuid', 'lex', 'ast', 'css', 'html', 'router', 'store', 'signal', 'proxy', 'retry', 'pool', 'buffer', 'url', 'query', 'schema', 'diff', 'graph', 'trie', 'heap', 'hash', 'mutex']
const PREFIXES = ['fast', 'tiny', 'micro', 'lumen', 'astro', 'nano', 'pico', 'hyper', 'quick', 'neo', 'sharp', 'deep', 'safe', 'plain', 'swift', 'lazy', 'pure', 'smart', 'super', 'easy']
const SUFFIXES = ['', '-core', '-utils', '-js', '-lite', '-kit', '-x', '-plus']
const TOOLS = ['test', 'lint', 'bundle', 'mock', 'bench', 'cover', 'watch', 'format', 'assert', 'snapshot']
const AREAS = ['apps', 'services', 'packages', 'tools']
const WORDS = ['web', 'admin', 'api', 'auth', 'billing', 'search', 'ui', 'icons', 'forms', 'charts', 'mail', 'jobs', 'cli', 'docs', 'config', 'logger', 'metrics', 'store', 'sdk', 'gateway', 'editor', 'media', 'i18n', 'theme']

function pick<T>(list: readonly T[], next: Random): T {
  return at(list, next(list.length))
}

function names(count: number, tooling: boolean, next: Random): string[] {
  const found = new Set<string>()
  while (found.size < count) {
    const stem = tooling ? `${pick(TOOLS, next)}-${pick(STEMS, next)}` : pick(STEMS, next)
    const name = `${pick(PREFIXES, next)}-${stem}${pick(SUFFIXES, next)}`
    found.add(found.has(name) ? `${name}-${found.size}` : name)
  }
  return [...found]
}

type Release = { readonly name: number; readonly id: string; deps: number[]; readonly unresolved: boolean; readonly incomplete: boolean }

type World = { readonly production: number; readonly tooling: number; readonly versions: readonly number[][]; readonly releases: readonly Release[] }

// Names after a name are lower level, so dependencies point forward but for a few cycles.
function ecosystem(scale: number, next: Random): World {
  const production = names(1900 * scale, false, next)
  const tooling = names(500 * scale, true, next)
  const all = [...production, ...tooling]
  const versions = all.map((): number[] => [])
  const releases: Release[] = []
  for (const [name, text] of all.entries()) {
    const count = next(4) === 0 ? 2 + next(2) : 1
    for (let version = 0; version < count; version++) {
      const roll = next(200)
      at(versions, name).push(releases.length)
      releases.push({
        name,
        id: `pkg:npm/${text}@${1 + next(9)}.${count - version + next(12)}.${next(20)}`,
        deps: [],
        unresolved: roll < 2,
        incomplete: roll < 1,
      })
    }
  }
  const pickVersion = (name: number) => {
    const found = at(versions, name)
    return at(found, next(10) < 7 ? 0 : next(found.length))
  }
  const span = Math.max(8, Math.round(0.12 * production.length))
  for (const release of releases) {
    if (release.unresolved) {
      continue
    }
    const isTool = release.name >= production.length
    const first = isTool ? production.length : 0
    const level = (release.name - first) / (isTool ? tooling.length : production.length)
    const deps = new Set<number>()
    for (let left = next(1 + Math.round(7 * (1 - level))); left > 0; left--) {
      const ownFamily = isTool && next(3) > 0
      const from = isTool && !ownFamily ? Math.round(production.length / 2) : release.name
      const target = from + 1 + Math.floor((next(1000) / 1000) ** 2 * span)
      if (target < (ownFamily ? all.length : production.length)) {
        deps.add(pickVersion(target))
      }
    }
    if (next(250) === 0 && release.name > first) {
      deps.add(pickVersion(first + next(release.name - first)))
    }
    release.deps = [...deps]
  }
  return { production: production.length, tooling: tooling.length, versions, releases }
}

type MemberPlan = { readonly key: string; readonly main: number[]; readonly modules: number[]; readonly dev: number[]; readonly overrides: Map<number, number> }

function memberPlans(scale: number, world: World, next: Random): MemberPlan[] {
  const keys = new Set<string>(['.'])
  while (keys.size < 32 * scale) {
    keys.add(`${pick(AREAS, next)}/${pick(WORDS, next)}${keys.size > WORDS.length ? `-${next(100)}` : ''}`)
  }
  const latest = (name: number) => at(at(world.versions, name), 0)
  const top = (first: number, size: number, count: number) =>
    [...new Set(Array.from({ length: count }, () => latest(first + next(Math.max(1, Math.round(size * 0.3))))))]
  const listed = [...keys]
  return listed.map((key, member) => {
    const root = member === 0
    const overrides = new Map<number, number>()
    for (let left = next(4) === 0 ? 1 + next(3) : 0; left > 0; left--) {
      const name = next(world.production)
      const found = at(world.versions, name)
      if (found.length > 1) {
        overrides.set(name, at(found, 1 + next(found.length - 1)))
      }
    }
    return {
      key,
      main: root ? [] : top(0, world.production, 4 + next(11)),
      modules: root ? [] : [...new Set(Array.from({ length: next(4) }, () => member + 1 + next(listed.length)))].filter(m => m < listed.length),
      dev: top(world.production, world.tooling, root ? 8 : 1 + next(6)),
      overrides,
    }
  })
}

function memberGraph(world: World, plan: MemberPlan) {
  const resolved = (release: number) => plan.overrides.get(at(world.releases, release).name) ?? release
  const positions = new Map<number, number>()
  const order: number[] = []
  const visit = (release: number): number => {
    const found = resolved(release)
    if (!positions.has(found)) {
      positions.set(found, order.push(found) - 1)
      for (const dep of at(world.releases, found).deps) {
        visit(dep)
      }
    }
    return got(positions, found)
  }
  const main = plan.main.map(visit)
  const dev = plan.dev.map(visit)
  const modules = plan.modules.map((_, module) => order.length + module)
  const children = order.map(release => at(world.releases, release).deps.map(dep => got(positions, resolved(dep))))
  return { order, children: [...children, ...modules.map(() => [])], groups: [[...main, ...modules], dev] }
}

export async function syntheticDocument(seed: number, scale = 1): Promise<string> {
  const next = randomOf(seed)
  const world = ecosystem(scale, next)
  const plans = memberPlans(scale, world, next)
  const graphs = plans.map(plan => memberGraph(world, plan))
  const used = [...new Set(graphs.flatMap(graph => graph.order))].sort((a, b) => a - b)

  const store = new MicroSBOMStore((id: string) => id)
  const packages = store.batch()
  const refs = new Map(used.map(release => [release, packages.add({ kind: 'package', id: at(world.releases, release).id })]))
  const packageNode = await packages.commit()
  const nodeOf = (release: number) => packageNode(got(refs, release))
  const encoder = new LockfileWorkspace(store)
  const devGroups: [number, number][] = []
  for (const [member, plan] of plans.entries()) {
    const graph = at(graphs, member)
    const subjects = graph.order.map((release): LockfileSubject => {
      const { unresolved, incomplete } = at(world.releases, release)
      const pkg = nodeOf(release)
      return incomplete ? { package: pkg, unresolved: true, incomplete: true } : unresolved ? { package: pkg, unresolved: true } : { package: pkg }
    })
    const modules = plan.modules.map((module): LockfileSubject => ({ member: at(plans, module).key }))
    const groups = ['main', 'dev']
      .map((name, index) => ({ name, direct: at(graph.groups, index) }))
      .filter(({ direct }) => direct.length > 0)
    await encoder.addMember({ key: plan.key, groups }, lockfileGraph([...subjects, ...modules], graph.children))
    const dev = groups.findIndex(({ name }) => name === 'dev')
    if (dev >= 0) {
      devGroups.push([member, dev])
    }
  }
  const lockfile = await encoder.commit(at(plans, 0).key)
  const batch = store.batch()
  const producer = batch.add({ kind: 'producer', tool: 'interactive-example', workspaces: [lockfile.workspace] })
  const node = await batch.commit()
  const overlays = new MicroSBOMOverlays(store, REGISTRY)
  for (const [member, group] of devGroups) {
    overlays.set(DEVELOPMENT, [node(producer), lockfile.workspace, at(lockfile.members, member), at(at(lockfile.groups, member), group)], true)
  }
  const chunks: string[] = []
  for await (const chunk of exportMicroSBOM(overlays, { encoding: 'micrograph' })) {
    chunks.push(chunk)
  }
  return chunks.join('')
}

type Node = MicroSBOMNodeInput<string>

export type DocumentIndex = {
  // By position: a node is its record's place among the node blocks, in block order.
  readonly nodes: readonly Node[]
  // The package block is first, so a package's index is its position.
  readonly packages: readonly string[]
  readonly edges: number
}

function edgesOf(node: Node): number {
  let count = 0
  for (const value of Object.values(node)) {
    count += Array.isArray(value) ? value.length : typeof value === 'number' ? 1 : 0
  }
  return count
}

export async function indexDocument(document: Uint8Array): Promise<DocumentIndex> {
  const nodes = await microSBOMNodesOf(document)
  return {
    nodes,
    packages: nodes.flatMap(node => (node.kind === 'package' ? [node.id] : [])),
    edges: nodes.reduce((sum, node) => sum + edgesOf(node), 0),
  }
}

type Topology = { readonly band: number[]; readonly rank: number[]; readonly dependsOn: number[][] }

function topology({ nodes, packages }: DocumentIndex): Topology {
  const subject = (position: number) => {
    const node = at(nodes, position)
    return node.kind === 'dependency' && node.package !== undefined ? node.package : -1
  }
  const depth = new Map<number, number>()
  let deepest = 0
  for (const group of nodes) {
    if (group.kind !== 'dependencyGroup') {
      continue
    }
    const replaced = new Map(
      (group.replacements ?? []).map(position => {
        const replacement = at(nodes, position)
        if (replacement.kind !== 'replacement') {
          throw new Error(`Node ${position} is a ${replacement.kind}`)
        }
        return [replacement.from, replacement.to]
      }),
    )
    const seen = new Set<number>()
    let frontier = group.direct ?? []
    for (let level = 0; frontier.length > 0; level++) {
      const found = [...new Set(frontier)].filter(position => !seen.has(position))
      for (const position of found) {
        seen.add(position)
        depth.set(position, Math.min(depth.get(position) ?? level, level))
        deepest = Math.max(deepest, level)
      }
      frontier = found.flatMap(position => {
        const node = at(nodes, position)
        return node.kind === 'dependency' ? (node.dependsOn ?? []).map(child => replaced.get(child) ?? child) : []
      })
    }
  }
  const unreached = deepest + 1
  const band = packages.map(() => unreached)
  const parents = packages.map((): number[] => [])
  const dependsOn = packages.map((): number[] => [])
  for (const [position, node] of nodes.entries()) {
    const pkg = subject(position)
    if (pkg < 0 || node.kind !== 'dependency') {
      continue
    }
    band[pkg] = Math.min(at(band, pkg), depth.get(position) ?? unreached)
    for (const child of node.dependsOn ?? []) {
      const below = subject(child)
      if (below >= 0) {
        at(parents, below).push(pkg)
        at(dependsOn, pkg).push(below)
      }
    }
  }
  const levels = Array.from({ length: unreached + 1 }, (): number[] => [])
  for (const [pkg, level] of band.entries()) {
    at(levels, level).push(pkg)
  }
  const rank = packages.map(() => 0)
  for (const [level, members] of levels.entries()) {
    const key = new Map(
      members.map(pkg => {
        const above = at(parents, pkg).filter(parent => band[parent] === level - 1)
        return [pkg, above.length ? above.reduce((sum, parent) => sum + at(rank, parent), 0) / above.length : 0]
      }),
    )
    members.sort((a, b) => got(key, a) - got(key, b) || a - b)
    for (const [order, pkg] of members.entries()) {
      rank[pkg] = order / Math.max(1, members.length - 1)
    }
  }
  return { band, rank, dependsOn: dependsOn.map(list => [...new Set(list)]) }
}

const pkg = Q.named('package', 'id', Q.param('id'))
const deps = pkg.listers('subject', 'dependency')
const devUses = Q.subjects('group').where(Q.overlay(DEVELOPMENT).exists()).under('use')

type Needs = 'development' | 'declarations'

type Query = { readonly query: QueryExpr<GraphQuerySort>; readonly text: string; readonly needs?: Needs }

const QUERIES = {
  dependents: { query: Q.dependents(pkg, undefined, 'all'), text: 'dependents(pkg, cross: all)' },
  bringsIn: { query: Q.dependencies(pkg, undefined, 'all'), text: 'dependencies(pkg, cross: all)' },
  dropped: { query: Q.dropped(pkg, { cross: 'all' }), text: 'dropped(pkg, cross: all)' },
  why: { query: Q.why(pkg, 6, { cross: 'all', total: true }), text: 'why(pkg, k: 6, cross: all, total)' },
  members: { query: Q.paths('group', Q.nodes('member'), deps, 'all').count(), text: 'count(paths(group, all, nodes(member), deps(pkg)))' },
  directDependents: { query: Q.dependents(pkg, 1, 'all'), text: 'dependents(pkg, depth: 1, cross: all)' },
  introducedBy: { query: Q.introducedBy('use', pkg, 'all'), text: 'introducedBy(pkg, cross: all)' },
  explain: { query: Q.explain(pkg, [], { cross: 'all' }), text: 'explain(pkg, [], cross: all)' },
  declared: {
    query: Q.subjects('memberDependency').at(deps).where(Q.overlay('declarations').exists()),
    text: 'where(at(subjects(memberDependency), deps(pkg)), declarations)',
    needs: 'declarations',
  },
  search: { query: Q.nodes('package', 'id', Q.param('glob')), text: 'nodes(package, id, glob)' },
  variants: { query: Q.variants(), text: 'variants()' },
  prodGroups: {
    query: Q.subjects('use').at(deps).except(devUses).up('group'),
    text: 'up(at(subjects(use), deps(pkg)) − D, group), D = under(where(subjects(group), example.development), use)',
    needs: 'development',
  },
  devGroups: {
    query: Q.subjects('use').at(deps).intersect(devUses).up('group'),
    text: 'up(at(subjects(use), deps(pkg)) ∩ D, group)',
    needs: 'development',
  },
  devOnly: {
    query: Q.subjects('use').intersect(devUses).up('package').ends().except(Q.subjects('use').except(devUses).up('package').ends()),
    text: 'ends(up(subjects(use) ∩ D, package)) − ends(up(subjects(use) − D, package))',
    needs: 'development',
  },
} satisfies Record<string, Query>

type QueryName = keyof typeof QUERIES

const HOVER: readonly QueryName[] = ['dependents', 'bringsIn', 'dropped']

const FOCUS: readonly QueryName[] = ['prodGroups', 'devGroups', 'introducedBy', 'declared', 'why', 'dropped', 'bringsIn', 'members', 'directDependents', 'explain']

// Listing `why` on a dense graph can hold far more than the engine's default, which follows document size.
const WHY_MEMORY = 256_000_000
const TIME_LIMIT_MS = 10_000

type Listed =
  | { readonly sort: 'nodes'; readonly nodes: readonly number[] }
  | { readonly sort: 'subjects'; readonly paths: readonly (readonly number[])[] }
  | Exclude<GraphQueryValue, { readonly sort: 'nodes' | 'subjects' | 'occurrences' }>

type Outcome<Value> = { readonly stats: GraphQueryStats } & (
  | ({ readonly ok: true } & Value)
  | { readonly ok: false; readonly error: GraphQueryFailure }
)

type Timing = { readonly query: QueryName; readonly memoryLimit: number; readonly wallMs: number; readonly caveat: number }

type Timed = Timing & Outcome<{}>

type Answer = Timing & Outcome<{ readonly value: Listed }>

function added(a: GraphQueryStats, b: GraphQueryStats): GraphQueryStats {
  return { ms: a.ms + b.ms, steps: a.steps + b.steps, held: Math.max(a.held, b.held), built: a.built + b.built }
}

export type Ran = (run: { readonly stats: GraphQueryStats; readonly error?: GraphQueryFailure }) => void

/** A caller's limits for a run and its listing, and where its stats go, in place of the explorer's own. */
export type Runs = { readonly limits: GraphListOptions & { readonly timeLimitMs: number; readonly memoryLimit: number }; readonly ran: Ran }

class Explorer {
  readonly engine: GraphQueryEngine
  readonly plans = new Map<string, GraphQueryPlan>()
  answered = 0
  private turn: Promise<unknown> = Promise.resolve()
  private readonly ran: Ran

  constructor(engine: GraphQueryEngine, has: ReadonlySet<Needs>, ran: Ran) {
    this.engine = engine
    this.ran = ran
    for (const [name, query] of Object.entries(QUERIES)) {
      if (!('needs' in query) || has.has(query.needs)) {
        this.plans.set(name, engine.compile(query.query))
      }
    }
  }

  // One run at a time, skipped when its asker is gone by its turn, so abandoned hovers cost nothing.
  ask(query: QueryName, params: Record<string, string> = {}, live: () => boolean = () => true, runs?: Runs): Promise<Answer | undefined> {
    const turn = this.turn.then(() => (live() ? this.run(query, params, runs) : undefined))
    this.turn = turn.catch(() => undefined)
    return turn
  }

  private async run(query: QueryName, params: Record<string, string>, runs?: Runs): Promise<Answer> {
    const plan = got(this.plans, query)
    const { defaultMemoryLimit } = this.engine
    const { limits, ran }: Runs = runs ?? {
      limits: { timeLimitMs: TIME_LIMIT_MS, memoryLimit: query === 'why' ? Math.max(WHY_MEMORY, defaultMemoryLimit) : defaultMemoryLimit },
      ran: this.ran,
    }
    const { memoryLimit, timeLimitMs } = limits
    const started = performance.now()
    const result = await this.engine.run(plan, { ...limits, params })
    this.answered++
    const caveat = result.problems.reduce((sum, problem) => sum + problem.nodes.length, 0)
    const outcome: Outcome<{ readonly value: Listed }> = result.ok
      ? await this.listed(result.value, result.stats, { ...limits, timeLimitMs: Math.max(1, timeLimitMs - result.stats.ms) })
      : { ok: false, error: result.error, stats: result.stats }
    ran(outcome.ok ? { stats: outcome.stats } : { stats: outcome.stats, error: outcome.error })
    return { query, memoryLimit, wallMs: performance.now() - started, caveat, ...outcome }
  }

  // Sets and all-but answers are listed in a run of their own, charged to the same answer and its time limit.
  private async listed(value: GraphQueryValue, stats: GraphQueryStats, limits: GraphListOptions): Promise<Outcome<{ readonly value: Listed }>> {
    switch (value.sort) {
      case 'nodes': {
        if (!value.complemented) {
          return { ok: true, value: { sort: 'nodes', nodes: value.nodes }, stats }
        }
        if (!value.universe) {
          throw new Error('An all-but answer names its universe')
        }
        const listing = await value.universe.nodes(limits)
        if (!listing.ok) {
          return { ok: false, error: listing.error, stats: added(stats, listing.stats) }
        }
        const out = new Set(value.nodes)
        return { ok: true, value: { sort: 'nodes', nodes: listing.value.filter(node => !out.has(node)) }, stats: added(stats, listing.stats) }
      }
      case 'subjects': {
        const listing = await value.set.paths(limits)
        return listing.ok
          ? { ok: true, value: { sort: 'subjects', paths: listing.value }, stats: added(stats, listing.stats) }
          : { ok: false, error: listing.error, stats: added(stats, listing.stats) }
      }
      case 'occurrences':
        throw new Error('No query here answers occurrences')
      default:
        return { ok: true, value, stats }
    }
  }
}

function timed(answer: Answer): Timed {
  const { query, memoryLimit, wallMs, caveat, stats } = answer
  return answer.ok ? { query, memoryLimit, wallMs, caveat, stats, ok: true } : { query, memoryLimit, wallMs, caveat, stats, ok: false, error: answer.error }
}

// A producer is named by its source, its input's path, where it has one.
function projectName(node: Node & { readonly kind: 'producer' }): string {
  return node.source ?? node.tool
}

function labeller({ nodes }: DocumentIndex) {
  const name = (position: number) => {
    const node = at(nodes, position)
    switch (node.kind) {
      case 'member':
        return node.key
      case 'dependencyGroup':
        return node.name
      case 'package':
        return node.id
      case 'producer':
        return projectName(node)
      default:
        throw new Error(`Node ${position} is a ${node.kind}`)
    }
  }
  const dependency = (position: number) => {
    const node = at(nodes, position)
    if (node.kind !== 'dependency') {
      throw new Error(`Node ${position} is a ${node.kind}`)
    }
    return node.package !== undefined ? { label: name(node.package), pkg: node.package } : { label: `module ${name(node.member)}`, pkg: -1 }
  }
  // Alike members and groups are one node (§5), so one group may stand in several projects and members.
  const projectsOf = new Map<number, Set<string>>()
  for (const node of nodes) {
    if (node.kind !== 'producer') {
      continue
    }
    for (const workspace of node.workspaces) {
      const found = at(nodes, workspace)
      for (const member of found.kind === 'workspace' ? found.members : []) {
        projectsOf.set(member, (projectsOf.get(member) ?? new Set()).add(projectName(node)))
      }
    }
  }
  const usersOf = new Map<number, { readonly project: string; readonly member: string }[]>()
  for (const [position, node] of nodes.entries()) {
    if (node.kind === 'member') {
      for (const group of node.dependencyGroups ?? []) {
        for (const project of projectsOf.get(position) ?? []) {
          usersOf.set(group, [...(usersOf.get(group) ?? []), { project, member: node.key }])
        }
      }
    }
  }
  const groups = new Map([...usersOf].map(([group, users]) => [group, { group: name(group), users }]))
  return {
    dependency,
    group: (position: number) => got(groups, position),
    member: (position: number) => ({ member: name(position), projects: [...(projectsOf.get(position) ?? [])] }),
    // A subject path is [producer, workspace, member, group or dependency, …], one position per level.
    subject: (path: readonly number[]) => ({ project: name(at(path, 0)), member: name(at(path, 2)) }),
    use: (path: readonly number[]) => ({
      project: name(at(path, 0)),
      member: name(at(path, 2)),
      group: name(at(path, 3)),
      ...(path.length > 4 ? dependency(at(path, 4)) : {}),
    }),
  }
}

type Labels = ReturnType<typeof labeller>

function chainsOf(listings: readonly { readonly chains: readonly GraphChain[] }[], labels: Labels) {
  return listings.flatMap(listing =>
    listing.chains.map(([read, node, next]) => ({ ...labels.dependency(node), read, group: labels.group(read), next: next ?? -1 })),
  )
}

function perSource(counts: readonly GraphPathCount[], labels: Labels) {
  const totals = new Map<number, { total: bigint; targets: number }>()
  for (const { source, count } of counts) {
    const found = totals.get(source) ?? { total: 0n, targets: 0 }
    totals.set(source, { total: found.total + BigInt(count), targets: found.targets + 1 })
  }
  return [...totals]
    .sort(([, a], [, b]) => (b.total > a.total ? 1 : b.total < a.total ? -1 : 0))
    .map(([source, { total, targets }]) => ({ ...labels.member(source), total, targets }))
}

function unexpected(value: Listed): never {
  throw new Error(`Unexpected ${value.sort} answer`)
}

function packagesOf(value: Listed, index: DocumentIndex): number[] {
  return value.sort === 'nodes' ? value.nodes.filter(node => node < index.packages.length) : unexpected(value)
}

// Without bySource, all sources are one item, absent when nothing drops out.
function droppedOf(value: Listed): readonly number[] {
  return value.sort === 'dropped' ? (value.listings[0]?.packages ?? []) : unexpected(value)
}

function fileOf(value: unknown): string[] {
  return isObject(value) && typeof value['file'] === 'string' ? [value['file']] : []
}

// JSON has no bigint; exact path counts go out as decimal strings.
function json(value: unknown): string {
  return JSON.stringify(value, (_, item: unknown) => (typeof item === 'bigint' ? item.toString() : item))
}

// A package id written as a package URL names its type; any other id is counted apart.
function ecosystemOf(id: string): string {
  return /^pkg:([a-z0-9.+-]+)\//i.exec(id)?.[1]?.toLowerCase() ?? 'other'
}

export type ExplorerOptions = {
  readonly document: Uint8Array
  readonly source: string
  readonly ran?: Ran
}

export async function explorer({ document, source, ran = () => undefined }: ExplorerOptions) {
  const loadStarted = performance.now()
  const bytes = document.length
  const index = await indexDocument(document)
  const overlays = await MicroSBOMOverlays.load(document, (id: string) => id, REGISTRY)
  const numbering = await overlays.store.documentNumbering()
  const names = new Set<string>(overlays.names)
  const has = new Set<Needs>()
  if (names.has(DEVELOPMENT)) {
    has.add('development')
  }
  if (names.has('declarations')) {
    has.add('declarations')
  }
  const loadMs = performance.now() - loadStarted
  const engineStarted = performance.now()
  const explorer = new Explorer(new GraphQueryEngine(MICRO_SBOM_SPEC, document, { overlays }), has, ran)
  const engineMs = performance.now() - engineStarted
  const labels = labeller(index)
  const { band, rank, dependsOn } = topology(index)
  const focusQueries = FOCUS.filter(name => explorer.plans.has(name))

  const answered = async (query: QueryName) => {
    const found = await explorer.ask(query)
    if (!found) {
      throw new Error(`${query} was not asked`)
    }
    if (!found.ok) {
      throw new Error(`${query} failed (${found.error.kind}): ${found.error.message}`)
    }
    return found
  }
  const variants = await answered('variants')
  if (variants.value.sort !== 'variants') {
    unexpected(variants.value)
  }
  const readsOf = new Map<number, number>()
  for (const listing of variants.value.listings) {
    readsOf.set(listing.package, Math.max(readsOf.get(listing.package) ?? 0, listing.dependencies.length))
  }
  const devOnly = has.has('development') ? await answered('devOnly') : undefined
  const devOnlySet = new Set(devOnly ? packagesOf(devOnly.value, index) : [])
  const server = () => ({ answered: explorer.answered, rss: process.memoryUsage.rss() })

  const projects = index.nodes.flatMap(node => {
    if (node.kind !== 'producer') {
      return []
    }
    const members = new Set(node.workspaces.flatMap(workspace => {
      const found = at(index.nodes, workspace)
      return found.kind === 'workspace' ? found.members : []
    }))
    return [{ name: projectName(node), tool: node.tool, workspaces: node.workspaces.length, members: members.size }]
  })
  const ecosystems = new Map<string, number>()
  for (const id of index.packages) {
    const type = ecosystemOf(id)
    ecosystems.set(type, (ecosystems.get(type) ?? 0) + 1)
  }

  const overview = () => ({
    source,
    document: {
      bytes,
      nodes: index.nodes.length,
      edges: index.edges,
      packages: index.packages.length,
      members: index.nodes.filter(node => node.kind === 'member').length,
      loadMs,
      engineMs,
    },
    development: has.has('development'),
    projects,
    ecosystems: [...ecosystems].sort(([, a], [, b]) => b - a),
    focus: focusQueries.map(query => ({ query, text: QUERIES[query].text })),
    packages: index.packages.map((id, position) => ({
      id,
      band: at(band, position),
      rank: at(rank, position),
      reads: readsOf.get(position) ?? 0,
      devOnly: devOnlySet.has(position),
    })),
    startup: [variants, ...(devOnly ? [devOnly] : [])].map(found => ({ ...timed(found), text: QUERIES[found.query].text })),
    server: server(),
  })

  const others = (value: Listed, pkg: number) => packagesOf(value, index).filter(node => node !== pkg)

  const pathsOf = (value: Listed) => (value.sort === 'subjects' ? value.paths : unexpected(value))
  const shapes: { readonly [Name in QueryName]?: (value: Listed, pkg: number) => unknown } = {
    dependents: others,
    bringsIn: others,
    dropped: droppedOf,
    directDependents: value => packagesOf(value, index),
    introducedBy: value => pathsOf(value).map(labels.use),
    members: value => (value.sort === 'count' ? perSource(value.counts, labels) : unexpected(value)),
    prodGroups: value => pathsOf(value).map(labels.use),
    devGroups: value => pathsOf(value).map(labels.use),
    declared: value =>
      pathsOf(value).map(path => ({
        ...labels.subject(path),
        files: overlays.valuesOf('declarations', path.map(position => numbering.node(position))).flatMap(fileOf),
      })),
    explain: value => {
      if (value.sort !== 'explain') {
        return unexpected(value)
      }
      const found = value.listings[0]
      return found && { states: found.states.length, edges: found.edges.length, reads: new Set(found.states.map(([read]) => read)).size }
    },
    why: value =>
      value.sort === 'why'
        ? { total: value.listings[0]?.total ?? 0, chains: chainsOf(value.listings, labels), paths: value.listings.flatMap(listing => listing.paths) }
        : unexpected(value),
  }

  const hover = async (pkg: number, live: () => boolean, runs?: Runs) => {
    const params = { id: at(index.packages, pkg) }
    // Queued at once, so no focus query runs between them.
    const answers = await Promise.all(HOVER.map(name => explorer.ask(name, params, live, runs)))
    if (!answers.every((found): found is Answer => found !== undefined)) {
      return undefined
    }
    return {
      pkg,
      ...Object.fromEntries(answers.map(found => [found.query, found.ok ? shapes[found.query]?.(found.value, pkg) : undefined])),
      timings: answers.map(timed),
      server: server(),
    }
  }

  // One line per answer as it is ready, so quick answers are not held back by slow ones.
  const focus = async (pkg: number, live: () => boolean, write: (line: unknown) => void) => {
    const params = { id: at(index.packages, pkg) }
    write({ dependsOn: at(dependsOn, pkg) })
    for (const name of focusQueries) {
      const found = await explorer.ask(name, params, live)
      if (!found) {
        return
      }
      write({ query: name, value: found.ok ? shapes[name]?.(found.value, pkg) : undefined, timings: [timed(found)], server: server() })
    }
  }

  const search = async (glob: string, live: () => boolean) => {
    const found = await explorer.ask('search', { glob }, live)
    if (!found) {
      return undefined
    }
    const matched = found.ok ? packagesOf(found.value, index) : undefined
    return { packages: matched?.slice(0, 50), total: matched?.length, timings: [timed(found)], server: server() }
  }

  // `path` is below where the page is mounted.
  async function route(req: IncomingMessage, res: ServerResponse, path: string): Promise<void> {
    const url = new URL(req.url ?? '/', 'http://localhost')
    let closed = false
    res.on('close', () => {
      closed = !res.writableFinished
    })
    const live = () => !closed
    const asked = url.searchParams.get('p')
    const pkg = asked ? Number(asked) : -1
    const known = Number.isInteger(pkg) && pkg >= 0 && pkg < index.packages.length
    const send = (body: unknown) => {
      if (body !== undefined && !closed) {
        sendJson(res, 200, body)
      }
    }
    switch (path) {
      case '/api/overview':
        return send(overview())
      case '/api/hover':
        return known ? send(await hover(pkg, live)) : notFound(res)
      case '/api/focus':
        if (!known) {
          return notFound(res)
        }
        res.writeHead(200, { 'content-type': 'application/x-ndjson', 'cache-control': 'no-store' })
        try {
          await focus(pkg, live, line => res.write(`${json(line)}\n`))
        } catch (error) {
          res.write(`${json({ error: error instanceof Error ? error.message : String(error) })}\n`)
        }
        res.end()
        return
      case '/api/search':
        return send(await search(`*${url.searchParams.get('q') ?? ''}*`, live))
      default:
        return notFound(res)
    }
  }

  return { route, hover, packages: index.packages.length, band, rank, server, loadMs, engineMs }
}

type View = Awaited<ReturnType<typeof explorer>>

/** The most bytes one added file may hold. */
export const MAX_UPLOAD = 256 * 2 ** 20

const DEMO_SEED = 1
const DEMO_SCALE = 3

export const demoName = (seed: number, scale: number) => `synthetic monorepo (seed ${seed}, scale ${scale})`

type Input = { readonly name: string; readonly bytes: number }

type Add = Input & {
  readonly readMs: number
  readonly composeMs: number
  readonly writeMs: number
  readonly viewMs: number
  readonly rssBefore: number
  readonly rssAfter: number
  readonly rssPeak: number
  readonly digest: string
  readonly changed: boolean
}

type Written = { readonly bytes: number; readonly digest: string; brotli: number | undefined }

export class RefusedInput extends Error {}

function emptyComposition() {
  return new MicroSBOMOverlays(new MicroSBOMStore((id: string) => id), REGISTRY)
}

async function readInput(bytes: Uint8Array) {
  let text: string
  try {
    text = new TextDecoder('utf-8', { fatal: true }).decode(bytes)
  } catch {
    throw new RefusedInput('The file is not UTF-8 text, so no MicroSBOM')
  }
  try {
    return await importMicroSBOM(text, (id: string) => id, REGISTRY)
  } catch (error) {
    throw new RefusedInput(`Not a MicroSBOM this explorer reads: ${error instanceof Error ? error.message : String(error)}`)
  }
}

/**
 * Files composed one add at a time (§6), and the explorer over what they compose to.
 * Adds run one at a time; queries keep running on the view they started on.
 */
export type ScanOptions = { readonly ran?: Ran; readonly maxUpload?: number }

export class Scan {
  private composed = emptyComposition()
  private readonly inputs: { readonly name: string; readonly bytes: Uint8Array }[] = []
  private readonly adds: Add[] = []
  private view: View | undefined
  private unshown: Uint8Array | undefined
  private written: Written | undefined
  private generation = 0
  private turn: Promise<unknown> = Promise.resolve()

  private readonly ran: Ran
  private readonly maxUpload: number

  constructor({ ran = () => undefined, maxUpload = MAX_UPLOAD }: ScanOptions = {}) {
    this.ran = ran
    this.maxUpload = maxUpload
  }

  private queued<T>(work: () => Promise<T>): Promise<T> {
    const next = this.turn.then(work)
    this.turn = next.catch(() => undefined)
    return next
  }

  /** Without `show`, the view stays on what was composed before until a later add or `refresh` shows it. */
  add(name: string, bytes: Uint8Array, show = true): Promise<Add> {
    return this.queued(async () => {
      const rssBefore = process.memoryUsage.rss()
      let rssPeak = rssBefore
      const sampler = setInterval(() => {
        rssPeak = Math.max(rssPeak, process.memoryUsage.rss())
      }, 5)
      try {
        const started = performance.now()
        const part = await readInput(bytes)
        const read = performance.now()
        try {
          part.copyTo(this.composed, await this.composed.store.addStore(part.store))
        } catch (error) {
          await this.recompose()
          throw new RefusedInput(`Does not compose with what is loaded: ${error instanceof Error ? error.message : String(error)}`)
        }
        this.inputs.push({ name, bytes })
        const composed = performance.now()
        const before = this.written?.digest
        const document = await this.write()
        const wrote = performance.now()
        const same = this.written?.digest === before && this.view !== undefined && this.unshown === undefined
        this.unshown = show || same ? undefined : document
        if (show && !same) {
          await this.show(document)
        }
        const viewed = performance.now()
        const digest = this.written?.digest ?? ''
        const add: Add = {
          name,
          bytes: bytes.length,
          readMs: read - started,
          composeMs: composed - read,
          writeMs: wrote - composed,
          viewMs: viewed - wrote,
          rssBefore,
          rssAfter: process.memoryUsage.rss(),
          rssPeak: Math.max(rssPeak, process.memoryUsage.rss()),
          digest,
          changed: digest !== before,
        }
        this.adds.push(add)
        return add
      } finally {
        clearInterval(sampler)
      }
    })
  }

  addDemo(seed = DEMO_SEED, scale = DEMO_SCALE): Promise<Add> {
    return syntheticDocument(seed, scale).then(text => this.add(demoName(seed, scale), new TextEncoder().encode(text)))
  }

  refresh(): Promise<void> {
    return this.queued(async () => {
      const document = this.unshown
      this.unshown = undefined
      if (document) {
        await this.show(document)
      }
    })
  }

  clear(): Promise<void> {
    return this.queued(async () => {
      this.composed = emptyComposition()
      this.inputs.length = 0
      this.adds.length = 0
      this.view = undefined
      this.unshown = undefined
      this.written = undefined
      this.generation++
    })
  }

  // A refused part may have added some of its nodes or values; the inputs before it compose again.
  private async recompose(): Promise<void> {
    this.composed = emptyComposition()
    for (const { bytes } of this.inputs) {
      const part = await readInput(bytes)
      part.copyTo(this.composed, await this.composed.store.addStore(part.store))
    }
  }

  private async write(): Promise<Uint8Array> {
    const encoder = new TextEncoder()
    const pieces: Uint8Array[] = []
    let length = 0
    for await (const chunk of exportMicroSBOM(this.composed, { encoding: 'micrograph' })) {
      const piece = encoder.encode(chunk)
      pieces.push(piece)
      length += piece.length
    }
    const document = new Uint8Array(length)
    let offset = 0
    for (const piece of pieces) {
      document.set(piece, offset)
      offset += piece.length
    }
    const written: Written = { bytes: length, digest: createHash('sha256').update(document).digest('hex'), brotli: undefined }
    this.written = written
    this.compress(written, document)
    return document
  }

  // One compression at a time, of the latest document only: queued ones would hold the threadpool the engine runs on.
  private compressing: Promise<unknown> = Promise.resolve()

  private compress(written: Written, document: Uint8Array): void {
    this.compressing = this.compressing.then(async () => {
      if (this.written === written) {
        written.brotli = (await promisify(brotliCompress)(document)).length
      }
    }).catch(() => undefined)
  }

  private async show(document: Uint8Array): Promise<void> {
    const source = this.inputs.length === 1 ? at(this.inputs, 0).name : `${this.inputs.length} files composed`
    this.view = await explorer({ document, source, ran: this.ran })
    this.generation++
  }

  state() {
    return {
      generation: this.view ? this.generation : null,
      shown: this.unshown === undefined,
      inputs: this.inputs.map(({ name, bytes }): Input => ({ name, bytes: bytes.length })),
      adds: this.adds,
      written: this.written ?? null,
      view: this.view ? { loadMs: this.view.loadMs, engineMs: this.view.engineMs } : null,
      maxUpload: this.maxUpload,
      demo: demoName(DEMO_SEED, DEMO_SCALE),
      rss: process.memoryUsage.rss(),
    }
  }

  async route(req: IncomingMessage, res: ServerResponse, path: string, page: ExplorerPage): Promise<void> {
    const url = new URL(req.url ?? '/', 'http://localhost')
    const post = req.method === 'POST'
    try {
      switch (`${req.method} ${path}`) {
        case 'GET /':
          res.writeHead(200, { 'content-type': 'text/html; charset=utf-8', 'cache-control': 'no-store' })
          res.end(page.html)
          return
        case 'GET /explorer.js':
          res.writeHead(200, { 'content-type': 'text/javascript; charset=utf-8', 'cache-control': 'no-store' })
          res.end(page.script)
          return
        case 'GET /api/scan':
        case 'GET /api/server':
          return sendJson(res, 200, this.state())
        case 'POST /api/add': {
          const bytes = await upload(req, this.maxUpload)
          const add = await this.add(url.searchParams.get('name') || 'unnamed', bytes, url.searchParams.get('view') !== '0')
          return sendJson(res, 200, { add, scan: this.state() })
        }
        case 'POST /api/demo':
          return sendJson(res, 200, { add: await this.addDemo(), scan: this.state() })
        case 'POST /api/refresh':
          await this.refresh()
          return sendJson(res, 200, { scan: this.state() })
        case 'POST /api/clear':
          await this.clear()
          return sendJson(res, 200, { scan: this.state() })
      }
    } catch (error) {
      if (error instanceof RefusedInput) {
        return sendJson(res, error instanceof TooLarge ? 413 : 400, { error: error.message })
      }
      throw error
    }
    if (post || !path.startsWith('/api/')) {
      return notFound(res)
    }
    const view = this.view
    if (!view) {
      return sendJson(res, 409, { error: 'Nothing is loaded' })
    }
    const asked = url.searchParams.get('g')
    if (asked !== null && asked !== String(this.generation)) {
      return sendJson(res, 409, { error: 'The scan has changed' })
    }
    return view.route(req, res, path)
  }
}

class TooLarge extends RefusedInput {}

function upload(req: IncomingMessage, limit: number): Promise<Uint8Array> {
  const declared = Number(req.headers['content-length'])
  if (declared > limit) {
    req.resume()
    return Promise.reject(new TooLarge(`The file holds ${declared} bytes, more than ${limit}`))
  }
  return new Promise((resolve, reject) => {
    const chunks: Buffer[] = []
    let length = 0
    req.on('data', (chunk: Buffer) => {
      length += chunk.length
      if (length > limit) {
        req.destroy()
        reject(new TooLarge(`The file holds more than ${limit} bytes`))
        return
      }
      chunks.push(chunk)
    })
    req.on('end', () => resolve(new Uint8Array(Buffer.concat(chunks, length))))
    req.on('error', reject)
  })
}

function sendJson(res: ServerResponse, status: number, body: unknown): void {
  res.writeHead(status, { 'content-type': 'application/json', 'cache-control': 'no-store' })
  res.end(json(body))
}

export type ExplorerPage = { readonly html: Uint8Array; readonly script: Uint8Array }

export async function explorerPage(): Promise<ExplorerPage> {
  const [html, script] = await Promise.all([
    readFile(new URL('./index.html', import.meta.url)),
    readFile(new URL('./explorer.js', import.meta.url)),
  ])
  return { html, script }
}

export type ServeOptions = {
  readonly files?: readonly { readonly name: string; readonly bytes: Uint8Array }[]
  readonly port?: number
  readonly maxUpload?: number
}

/** Serves a scan of `files`, or of the synthetic monorepo when there are none. */
export async function startExplorer({ files = [], port = 0, maxUpload }: ServeOptions = {}) {
  const scan = new Scan(maxUpload === undefined ? {} : { maxUpload })
  for (const [at, { name, bytes }] of files.entries()) {
    await scan.add(name, bytes, at === files.length - 1)
  }
  if (files.length === 0) {
    await scan.addDemo()
  }
  const page = await explorerPage()
  // Only this server's own names, so a page whose name rebinds to 127.0.0.1 cannot read the document.
  const hosts = new Set<string>()
  const http = createServer((req, res) => {
    // Another site's page can still send simple POSTs to this port; browsers mark them.
    const site = req.headers['sec-fetch-site']
    const crossSite = req.method !== 'GET' && site !== undefined && site !== 'same-origin' && site !== 'none'
    if (!hosts.has(req.headers.host ?? '') || crossSite) {
      res.writeHead(403, { 'content-type': 'text/plain' }).end('Forbidden')
      return
    }
    scan.route(req, res, new URL(req.url ?? '/', 'http://localhost').pathname, page).catch((error: unknown) => {
      if (!res.headersSent) {
        res.writeHead(500, { 'content-type': 'text/plain' })
      }
      res.end(error instanceof Error ? error.message : String(error))
    })
  })

  await new Promise<void>(resolve => http.listen(port, '127.0.0.1', resolve))
  const address: AddressInfo | string | null = http.address()
  const bound = typeof address === 'object' && address ? address.port : port
  hosts.add(`127.0.0.1:${bound}`).add(`localhost:${bound}`)
  return {
    url: `http://127.0.0.1:${bound}/`,
    scan,
    close: () => new Promise<void>(resolve => http.close(() => resolve())),
  }
}

function notFound(res: ServerResponse): void {
  res.writeHead(404, { 'content-type': 'text/plain' })
  res.end('Not found')
}

async function main(args: string[]): Promise<void> {
  const { values, positionals } = parseArgs({
    args,
    allowPositionals: true,
    options: { port: { type: 'string', default: '4949' } },
  })
  const files = await Promise.all(positionals.map(async file => ({ name: basename(file), bytes: new Uint8Array(await readFile(file)) })))
  const { url, scan } = await startExplorer({ files, port: Number(values.port) })
  for (const add of scan.state().adds) {
    console.log(`${add.name}: ${add.bytes} bytes, composed in ${Math.round(add.composeMs)} ms`)
  }
  console.log(`micrograph explorer on ${url}`)
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2)).catch((error: unknown) => {
    console.error(error instanceof Error ? error.message : error)
    process.exit(1)
  })
}
