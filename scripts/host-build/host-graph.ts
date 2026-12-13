// A seeded dependency graph of generic shapes, made in memory one workspace at a time.

export type ScannedShape = 'deep' | 'wide' | 'flat' | 'monorepo' | 'modules'

export type ScannedScope = 'build' | 'development' | 'optional' | 'provided' | 'runtime' | 'test'

export type ScannedPackage = {
  readonly id: string
  readonly registry: string
  readonly line: number
  readonly advisories: readonly string[]
}

// A place in a member's graph: a package of the workspace, by index, or another member, by key.
export type ScannedNode =
  | { readonly package: number; readonly unresolved: boolean; readonly incomplete: boolean; readonly dependsOn: number[] }
  | { readonly member: string; readonly dependsOn: number[] }

export type ScannedGroup = {
  readonly name: string
  readonly scope: ScannedScope
  readonly profile?: string
  readonly unresolved: boolean
  readonly incomplete: boolean
  readonly direct: readonly number[]
}

export type ScannedMember = {
  readonly key: string
  readonly package?: number
  readonly manifest: string
  readonly nodes: readonly ScannedNode[]
  readonly groups: readonly ScannedGroup[]
  readonly declared: readonly (readonly [node: number, line: number])[]
}

export type ScannedWorkspace = {
  readonly packages: readonly ScannedPackage[]
  readonly members: readonly ScannedMember[]
  readonly lockfile: string | undefined
  readonly environment: Readonly<Record<string, string>>
}

export type ScannedProducer = {
  readonly shape: ScannedShape
  readonly tool: string
  readonly version: string
  readonly source: string
  readonly run: string
  readonly workspaces: number
}

type GroupShape = { readonly name: string; readonly scope: ScannedScope; readonly share: number }

type Shape = {
  readonly name: ScannedShape
  readonly salt: number
  readonly manifest: string
  readonly lockfile?: string
  readonly registry: string
  readonly groups: readonly GroupShape[]
  readonly levels: number
  readonly fanOutMin: number
  readonly fanOutAlpha: number
  readonly fanOutMax: number
  readonly leaves: number
  // Long chains of single dependencies, as deep trees have.
  readonly chains: boolean
  readonly nested: number
  readonly cycles: boolean
  readonly memberAlpha: number
  readonly memberMax: number
  // The chance that a member, or a group, pins versions of its own: a replacement in lockfile form.
  readonly memberPins: number
  readonly groupPins: number
  readonly unresolved: number
}

const SHAPES: readonly Shape[] = [
  {
    name: 'deep',
    salt: 0,
    manifest: 'manifest.json',
    lockfile: 'lock.json',
    registry: 'https://registry.example/deep/',
    groups: [
      { name: 'main', scope: 'runtime', share: 1 },
      { name: 'dev', scope: 'development', share: 0.85 },
      { name: 'optional', scope: 'optional', share: 0.1 },
    ],
    levels: 14,
    fanOutMin: 2,
    fanOutAlpha: 1.6,
    fanOutMax: 40,
    leaves: 0.2,
    chains: true,
    nested: 0.06,
    cycles: true,
    memberAlpha: 1.1,
    memberMax: 300,
    memberPins: 0.1,
    groupPins: 0.1,
    unresolved: 0.002,
  },
  {
    name: 'wide',
    salt: 1,
    manifest: 'manifest.json',
    registry: 'https://registry.example/wide/',
    groups: [
      { name: 'main', scope: 'runtime', share: 1 },
      { name: 'test', scope: 'test', share: 0.9 },
      { name: 'runtime', scope: 'runtime', share: 0.3 },
      { name: 'provided', scope: 'provided', share: 0.2 },
    ],
    levels: 6,
    fanOutMin: 3,
    fanOutAlpha: 1.2,
    fanOutMax: 150,
    leaves: 0.35,
    chains: false,
    nested: 0,
    cycles: false,
    memberAlpha: 1,
    memberMax: 200,
    memberPins: 0.3,
    groupPins: 0.3,
    unresolved: 0.002,
  },
  {
    name: 'flat',
    salt: 2,
    manifest: 'manifest.json',
    lockfile: 'lock.json',
    registry: 'https://registry.example/flat/',
    groups: [
      { name: 'main', scope: 'runtime', share: 1 },
      { name: 'dev', scope: 'development', share: 0.6 },
    ],
    levels: 8,
    fanOutMin: 2,
    fanOutAlpha: 1.8,
    fanOutMax: 20,
    leaves: 0.5,
    chains: false,
    nested: 0,
    cycles: true,
    memberAlpha: 3,
    memberMax: 3,
    memberPins: 0,
    groupPins: 0.05,
    unresolved: 0.01,
  },
  {
    name: 'monorepo',
    salt: 3,
    manifest: 'manifest.json',
    lockfile: 'lock.json',
    registry: 'https://registry.example/monorepo/',
    groups: [
      { name: 'main', scope: 'runtime', share: 1 },
      { name: 'dev', scope: 'development', share: 0.7 },
      { name: 'build', scope: 'build', share: 0.3 },
    ],
    levels: 10,
    fanOutMin: 2,
    fanOutAlpha: 1.4,
    fanOutMax: 30,
    leaves: 0.25,
    chains: false,
    nested: 0.03,
    cycles: false,
    memberAlpha: 0.9,
    memberMax: 400,
    memberPins: 0.02,
    groupPins: 0.02,
    unresolved: 0.001,
  },
  {
    name: 'modules',
    salt: 4,
    manifest: 'manifest.json',
    lockfile: 'lock.json',
    registry: 'https://registry.example/modules/',
    groups: [
      { name: 'main', scope: 'runtime', share: 1 },
      { name: 'test', scope: 'test', share: 0.5 },
    ],
    levels: 8,
    fanOutMin: 2,
    fanOutAlpha: 1.3,
    fanOutMax: 60,
    leaves: 0.3,
    chains: false,
    nested: 0,
    cycles: false,
    memberAlpha: 2,
    memberMax: 5,
    memberPins: 0.5,
    groupPins: 0,
    unresolved: 0.003,
  },
]

const SYLLABLES = ['ba', 'ko', 'ri', 'te', 'mu', 'za', 'lo', 'fi', 'ne', 'su', 'dy', 'pa', 'xo', 'ge', 'vi', 'hu']
const MAX_VERSIONS = 10
const CHAIN_BLOCK = 1000
const CHAIN_LENGTH = 40

const SALT = { shape: 1, versions: 2, fanOut: 3, target: 4, version: 5, nested: 6, members: 7, direct: 8, pin: 9, flag: 10, module: 11, workspaces: 12, age: 13, group: 14, cycle: 15, advisory: 16 }

function hash(...parts: readonly number[]): number {
  let h = 0x9e3779b9
  for (const part of parts) {
    h = Math.imul(h ^ (part | 0), 0x85ebca6b)
    h ^= h >>> 13
    h = Math.imul(h, 0xc2b2ae35)
    h ^= h >>> 16
  }
  return h >>> 0
}

function unit(...parts: readonly number[]): number {
  return hash(...parts) / 0x1_0000_0000
}

function pareto(u: number, min: number, alpha: number): number {
  return min / Math.pow(1 - u, 1 / alpha)
}

function word(at: number): string {
  let text = ''
  let rest = at
  do {
    text += SYLLABLES[rest % SYLLABLES.length]
    rest = Math.floor(rest / SYLLABLES.length)
  } while (rest > 0)
  return text
}

function shapeOf(name: ScannedShape): Shape {
  const found = SHAPES.find(shape => shape.name === name)
  if (!found) {
    throw new Error(`No shape ${name}`)
  }
  return found
}

class Universe {
  readonly seed: number
  readonly shape: Shape
  readonly names: number
  private readonly levelSize: number

  constructor(seed: number, shape: Shape, names: number) {
    this.seed = seed
    this.shape = shape
    this.names = names
    this.levelSize = Math.max(1, Math.floor(names / shape.levels))
  }

  level(name: number): number {
    return Math.min(this.shape.levels - 1, Math.floor(name / this.levelSize))
  }

  versions(name: number): number {
    return 1 + Math.floor((MAX_VERSIONS - 1) * Math.pow(unit(this.seed, SALT.versions, this.shape.salt, name), 2.5))
  }

  id(name: number, version: number): string {
    const text = `${1 + (version >> 2)}.${version & 3}.${hash(this.seed, this.shape.salt, name, version) % 20}`
    return `example:${this.shape.name}/${word(name >> 4)}/${word(name)}@${text}`
  }

  popular(level: number, u: number): number {
    const start = Math.min(level, this.shape.levels - 1) * this.levelSize
    const rank = Math.min(this.levelSize - 1, Math.floor(pareto(u, 1, 0.5)) - 1)
    return Math.min(this.names - 1, start + rank)
  }

  dependsOn(name: number, version: number): number[] {
    const { shape, seed } = this
    const level = this.level(name)
    const out = new Set<number>()
    if (shape.chains && name % CHAIN_BLOCK < CHAIN_LENGTH && name + 1 < this.names) {
      out.add(name + 1)
    }
    if (level < shape.levels - 1) {
      const era = version >> 1
      const u = unit(seed, SALT.fanOut, shape.salt, name, era)
      const fanOut = u < shape.leaves ? 0 : Math.min(shape.fanOutMax, Math.floor(pareto((u - shape.leaves) / (1 - shape.leaves), shape.fanOutMin, shape.fanOutAlpha)))
      for (let k = 0; k < fanOut; k++) {
        const skip = Math.floor(-Math.log(1 - unit(seed, SALT.target, shape.salt, name, era, k, 1)) / Math.log(2))
        out.add(this.popular(level + 1 + skip, unit(seed, SALT.target, shape.salt, name, era, k, 2)))
      }
    }
    if (shape.cycles && level > 0 && name % this.levelSize < 20 && unit(seed, SALT.cycle, shape.salt, name, version) < 0.1) {
      out.add(this.popular(level - 1, unit(seed, SALT.cycle, shape.salt, name, version, 1)))
    }
    out.delete(name)
    return [...out]
  }
}

function advisoriesOf(universe: Universe, name: number, version: number): string[] {
  const u = unit(universe.seed, SALT.advisory, universe.shape.salt, name, version)
  return u < 0.03 ? Array.from({ length: 1 + (hash(universe.seed, name, version) % 2) }, (_, k) => `EX-${hash(universe.seed, SALT.advisory, name, k) % 100_000}`) : []
}

/** What a generated scan's size follows; everything else is drawn from `seed`. */
export type ScanShape = { readonly seed: number; readonly producers: number; readonly names: number }

// Fitted to the documents the recording writes, so a target size gives about that many bytes.
const BYTES_PER_PRODUCER = 42_000
// One universe of names for every scan size, so producers share packages alike at each size.
const NAMES = 30_000

export function scanShape(targetBytes: number, seed: number): ScanShape {
  const producers = Math.max(1, Math.round(targetBytes / BYTES_PER_PRODUCER))
  return { seed, producers, names: NAMES }
}

export class Scan {
  readonly shape: ScanShape
  private readonly universes = new Map<ScannedShape, Universe>()

  constructor(shape: ScanShape) {
    this.shape = shape
  }

  producer(p: number): ScannedProducer {
    const { seed } = this.shape
    const u = unit(seed, SALT.shape, p)
    const kind: ScannedShape = u < 0.4 ? 'deep' : u < 0.65 ? 'wide' : u < 0.8 ? 'flat' : u < 0.9 ? 'monorepo' : 'modules'
    const shape = shapeOf(kind)
    return {
      shape: kind,
      tool: `example-${kind}-tool`,
      version: `2.${p % 7}.0`,
      source: `repo-${p}/${shape.manifest}`,
      run: hash(seed, p).toString(16).padStart(8, '0'),
      workspaces: unit(seed, SALT.workspaces, p) < 0.9 ? 1 : 2 + (hash(seed, SALT.workspaces, p) % 3),
    }
  }

  private universe(kind: ScannedShape): Universe {
    let found = this.universes.get(kind)
    if (!found) {
      found = new Universe(this.shape.seed, shapeOf(kind), this.shape.names)
      this.universes.set(kind, found)
    }
    return found
  }

  workspace(p: number, w: number): ScannedWorkspace {
    const universe = this.universe(this.producer(p).shape)
    return new WorkspaceGenerator(universe, hash(p, w), `repo-${p}/${w === 0 ? '' : `w${w}/`}`).generate()
  }
}

type VersionOf = (name: number) => number

class WorkspaceGenerator {
  private readonly packages: ScannedPackage[] = []
  private readonly entries = new Map<number, number>()
  private readonly chosen = new Map<number, number>()
  private readonly depends = new Map<number, number[]>()
  private readonly universe: Universe
  private readonly id: number
  private readonly dir: string
  private readonly age: number

  constructor(universe: Universe, id: number, dir: string) {
    this.universe = universe
    this.id = id
    this.dir = dir
    this.age = unit(universe.seed, SALT.age, id)
  }

  private entry(name: number, version: number): number {
    const key = name * MAX_VERSIONS + version
    let at = this.entries.get(key)
    if (at === undefined) {
      const { universe } = this
      at = this.packages.push({
        id: universe.id(name, version),
        registry: universe.shape.registry,
        line: 1 + this.packages.length * 6,
        advisories: advisoriesOf(universe, name, version),
      }) - 1
      this.entries.set(key, at)
    }
    return at
  }

  private dependsOn(name: number, version: number): number[] {
    const key = name * MAX_VERSIONS + version
    let found = this.depends.get(key)
    if (found === undefined) {
      found = this.universe.dependsOn(name, version)
      this.depends.set(key, found)
    }
    return found
  }

  private readonly workspaceVersion: VersionOf = name => {
    let at = this.chosen.get(name)
    if (at === undefined) {
      const { universe, id, age } = this
      const latest = universe.versions(name) - 1
      const u = unit(universe.seed, SALT.version, id, name)
      at = u < 0.75 ? latest : Math.max(0, latest - 1 - Math.floor(age * 3 * unit(universe.seed, SALT.version, id, name, 1)))
      this.chosen.set(name, at)
    }
    return at
  }

  generate(): ScannedWorkspace {
    const { universe, id, dir } = this
    const { shape, seed } = universe
    const count = Math.min(shape.memberMax, Math.floor(pareto(unit(seed, SALT.members, id), 1, shape.memberAlpha)))
    const keys = Array.from({ length: count }, (_, j) =>
      shape.name === 'wide' ? `org.example${id}:${j === 0 ? 'parent' : word(j)}` : `${dir}${j === 0 ? '' : `${word(j)}/`}`,
    )
    const members: ScannedMember[] = []
    for (let j = 0; j < count; j++) {
      members.push(this.member(j, keys))
    }
    const environment: Record<string, string> = { [shape.name]: `${1 + (id % 5)}.${id % 10}.0` }
    return { packages: this.packages, members, lockfile: shape.lockfile && `${dir}${shape.lockfile}`, environment }
  }

  private picked(j: number, k: number, salt: number): number {
    const { universe, id } = this
    const { seed } = universe
    const level = Math.floor(-Math.log(1 - unit(seed, SALT.direct, id, j, salt, k, 1)) / Math.log(3))
    return universe.popular(level, unit(seed, SALT.direct, id, j, salt, k, 2))
  }

  private mainGroup(j: number): { names: number[]; modules: number[] } {
    const { universe, id } = this
    const { shape, seed } = universe
    const count = Math.min(shape.fanOutMax, Math.floor(pareto(unit(seed, SALT.direct, id, j, 0), 3, 1.4)))
    const names = Array.from({ length: count }, (_, k) => this.picked(j, k, 0))
    const modules: number[] = []
    for (let k = 0; j > 0 && k < hash(seed, SALT.module, id, j) % 3; k++) {
      const other = hash(seed, SALT.module, id, j, k) % j
      if (other > 0) {
        modules.push(other)
      }
    }
    return { names, modules }
  }

  private member(j: number, keys: readonly string[]): ScannedMember {
    const { universe, id, dir } = this
    const { shape, seed } = universe
    const key = keys[j] ?? ''
    const nodes: ScannedNode[] = []
    const positions = new Map<number, number>()
    const memberPositions = new Map<number, number>()
    const pick = (k: number, salt: number) => this.picked(j, k, salt)
    const pinned = new Map<number, number>()
    if (unit(seed, SALT.pin, id, j) < shape.memberPins) {
      for (let k = 0; k <= hash(seed, SALT.pin, id, j) % 3; k++) {
        const name = pick(k, 99)
        pinned.set(name, hash(seed, SALT.pin, id, j, k) % universe.versions(name))
      }
    }
    const memberVersion: VersionOf = name => pinned.get(name) ?? this.workspaceVersion(name)
    const place = (name: number, version: number, context: number, versionOf: VersionOf): number => {
      const pending: number[] = []
      const at = (n: number, v: number): number => {
        const entry = this.entry(n, v)
        const positionKey = entry * 8 + context
        let found = positions.get(positionKey)
        if (found === undefined) {
          const flag = unit(seed, SALT.flag, id, n, v)
          const unresolved = flag < shape.unresolved
          found = nodes.push({ package: entry, unresolved, incomplete: unresolved && flag < shape.unresolved / 4, dependsOn: [] }) - 1
          positions.set(positionKey, found)
          if (!unresolved) {
            pending.push(found, n, v)
          }
        }
        return found
      }
      const first = at(name, version)
      while (pending.length) {
        const v = pending.pop() ?? 0
        const n = pending.pop() ?? 0
        const from = pending.pop() ?? 0
        const out = nodes[from]?.dependsOn ?? []
        for (const target of this.dependsOn(n, v)) {
          let version = versionOf(target)
          if (shape.nested > 0 && unit(seed, SALT.nested, shape.salt, n, v, target) < shape.nested) {
            version = hash(seed, SALT.nested, shape.salt, n, v, target) % universe.versions(target)
          }
          out.push(at(target, version))
        }
      }
      return first
    }
    const memberPosition = (other: number, versionOf: VersionOf): number => {
      let at = memberPositions.get(other)
      if (at === undefined) {
        const dependsOn: number[] = []
        at = nodes.push({ member: keys[other] ?? '', dependsOn }) - 1
        memberPositions.set(other, at)
        const { names, modules } = this.mainGroup(other)
        const listed = new Set(names.map(name => place(name, versionOf(name), 0, versionOf)))
        for (const module of modules) {
          listed.add(memberPosition(module, versionOf))
        }
        dependsOn.push(...listed)
      }
      return at
    }
    const groups: ScannedGroup[] = []
    const declared = new Map<number, number>()
    for (const [g, group] of shape.groups.entries()) {
      if (g > 0 && unit(seed, SALT.group, id, j, g) >= group.share) {
        continue
      }
      const main = g === 0 ? this.mainGroup(j) : undefined
      const names = main?.names ?? Array.from({ length: Math.min(shape.fanOutMax, Math.floor(pareto(unit(seed, SALT.direct, id, j, g), 2, 1.4))) }, (_, k) => pick(k, g))
      const context = g > 0 && unit(seed, SALT.pin, id, j, g) < shape.groupPins ? g : 0
      const groupPinned = new Map<number, number>()
      if (context) {
        const name = pick(g, 77)
        groupPinned.set(name, (memberVersion(name) + 1) % universe.versions(name))
      }
      const groupVersion: VersionOf = name => groupPinned.get(name) ?? memberVersion(name)
      const direct = new Set<number>()
      for (const name of names) {
        const at = place(name, groupVersion(name), context, groupVersion)
        direct.add(at)
        if (!declared.has(at)) {
          declared.set(at, 4 + declared.size)
        }
      }
      for (const other of main?.modules ?? []) {
        direct.add(memberPosition(other, groupVersion))
      }
      const flag = unit(seed, SALT.flag, id, j, g, -1)
      if (direct.size > 0) {
        const profile = shape.name === 'wide' && unit(seed, SALT.group, id, j, g, 1) < 0.2 ? `profile-${hash(seed, id, g) % 4}` : undefined
        groups.push({ name: group.name, scope: group.scope, ...(profile === undefined ? {} : { profile }), unresolved: flag < 0.01, incomplete: flag < 0.002, direct: [...direct] })
      }
    }
    const isPackage = j > 0 && unit(seed, SALT.members, id, j, 1) < 0.7
    const memberDir = shape.name === 'wide' ? `${dir}${j === 0 ? '' : `${word(j)}/`}` : key
    return {
      key,
      ...(isPackage ? { package: this.memberPackage(j) } : {}),
      manifest: `${memberDir}${shape.manifest}`,
      nodes,
      groups,
      declared: [...declared],
    }
  }

  private memberPackage(j: number): number {
    const { universe, id } = this
    return this.packages.push({
      id: `example:${universe.shape.name}/member-${id}/${word(j)}@1.0.0`,
      registry: universe.shape.registry,
      line: 1 + this.packages.length * 6,
      advisories: [],
    }) - 1
  }
}

/** Visits each group's dependencies once, depth first, as a scanner walks them; `visit` takes the node. */
export function walkGroup(member: ScannedMember, group: ScannedGroup, seen: Uint32Array, stamp: number, visit: (node: number) => void): void {
  const stack: number[] = []
  for (let at = group.direct.length - 1; at >= 0; at--) {
    stack.push(group.direct[at] ?? 0)
  }
  while (stack.length) {
    const node = stack.pop() ?? 0
    if (seen[node] === stamp) {
      continue
    }
    seen[node] = stamp
    visit(node)
    const dependsOn = member.nodes[node]?.dependsOn ?? []
    for (let at = dependsOn.length - 1; at >= 0; at--) {
      stack.push(dependsOn[at] ?? 0)
    }
  }
}
