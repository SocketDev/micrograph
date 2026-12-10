import { lastAtMost } from '../util/arrays.js'
import { shouldYieldEventLoop, yieldEventLoop } from '../util/yield.js'

import type { RichSBOMKind } from '../format/document.js'
import type { RichSBOMSubjectKind } from './overlay-registry.js'

export const RICH_SBOM_SUBJECT_PATHS: {
  readonly [Kind in RichSBOMSubjectKind]: readonly RichSBOMKind[]
} = {
  producer: ['producer'],
  workspace: ['producer', 'workspace'],
  member: ['producer', 'workspace', 'member'],
  group: ['producer', 'workspace', 'member', 'dependencyGroup'],
  use: ['producer', 'workspace', 'member', 'dependencyGroup', 'dependency'],
  memberDependency: ['producer', 'workspace', 'member', 'dependency'],
  package: ['package'],
  producerPackage: ['producer', 'package'],
}

/** Each edge list is in document order. */
export type RichSBOMSubjectGraph = {
  readonly size: number
  readonly producers: readonly number[]
  readonly packages: readonly number[]
  workspaces(producer: number): ArrayLike<number>
  members(workspace: number): ArrayLike<number>
  unreached(workspace: number): ArrayLike<number>
  memberPackage(member: number): number | undefined
  groups(member: number): ArrayLike<number>
  direct(group: number): ArrayLike<number>
  replacements(group: number): ReadonlyMap<number, number>
  dependsOn(dependency: number): ArrayLike<number>
  dependencyPackage(dependency: number): number | undefined
}

export class RichSBOMBudgetError extends Error {
  constructor(
    readonly budget: 'treeBudget',
    readonly limit: number,
  ) {
    super(
      `The dependency trees take more than the host's ${budget} of ${limit}`,
    )
  }
}

/**
 * Counts the dependencies read to list distinct trees: each group's walk,
 * each member's dependencies in its workspace, each producer's packages.
 */
export class RichSBOMTreeMeter {
  used = 0

  constructor(readonly limit = Infinity) {}

  charge(reads: number): void {
    this.used += reads
    if (this.used > this.limit) {
      throw new RichSBOMBudgetError('treeBudget', this.limit)
    }
  }
}

type List = readonly number[]

const NONE: ReadonlyMap<number, number> = new Map()

// Counts past this cannot be told apart, so they compare as Infinity.
function sum(x: number, y: number): number {
  const total = x + y
  return total > Number.MAX_SAFE_INTEGER ? Infinity : total
}

/**
 * Lists each distinct tree once and counts subjects from the lists, so a
 * group many members share is walked once whatever its subjects number.
 */
export class RichSBOMSubjectIndex {
  private readonly workspaceLists = new Map<number, List>()
  private readonly memberLists = new Map<number, List>()
  private readonly groupLists = new Map<number, List>()
  private readonly walks = new Map<number, List>()
  private readonly unreachedWalks = new Map<number, List>()
  private readonly producerPackageLists = new Map<number, List>()
  private readonly memberDependencyLists = new Map<number, Map<number, List>>()
  private readonly unions = new Map<string, List>()
  private readonly sums = new Map<
    RichSBOMSubjectKind,
    Map<number, Float64Array>[]
  >()
  private readonly indices = new WeakMap<List, Map<number, number>>()
  // Lookups in walk order ask for one list's index in turn.
  private lastList: List | undefined
  private lastIndex = new Map<number, number>()
  private readonly marks: Uint32Array[] = []
  private turn = 0

  constructor(
    private readonly graph: RichSBOMSubjectGraph,
    readonly meter = new RichSBOMTreeMeter(),
  ) {}

  /**
   * How many subjects `scope` covers, or undefined when no subject path
   * starts with it.
   */
  async count(
    kind: RichSBOMSubjectKind,
    scope: readonly number[],
  ): Promise<number | undefined> {
    const depth = RICH_SBOM_SUBJECT_PATHS[kind].length
    if (scope.length > depth) {
      return undefined
    }
    for (let level = 0; level < scope.length; level++) {
      const list = await this.list(kind, level, scope)
      if (!this.indexIn(list).has(scope[level] ?? -1)) {
        return undefined
      }
    }
    return this.total(kind, scope.length, scope)
  }

  /** `path` is reused: it is valid during its visit only. */
  async forEach(
    kind: RichSBOMSubjectKind,
    visit: (path: readonly number[]) => void,
  ): Promise<number> {
    const depth = RICH_SBOM_SUBJECT_PATHS[kind].length
    const path: number[] = []
    let count = 0
    const descend = async (level: number): Promise<void> => {
      for (const node of await this.list(kind, level, path)) {
        if (shouldYieldEventLoop()) {
          await yieldEventLoop()
        }
        path[level] = node
        if (level + 1 === depth) {
          count++
          visit(path)
        } else {
          await descend(level + 1)
        }
      }
    }
    await descend(0)
    path.length = depth
    return count
  }

  /**
   * The position, among the subjects under `scope`, of the first subject
   * under `path`, which starts with `scope`; -1 for none. `scope` must be
   * counted.
   */
  offset(
    kind: RichSBOMSubjectKind,
    scope: readonly number[],
    path: readonly number[],
  ): number {
    const depth = RICH_SBOM_SUBJECT_PATHS[kind].length
    let offset = 0
    for (let level = scope.length; level < path.length; level++) {
      const at = this.indexIn(this.listed(kind, level, path)).get(
        path[level] ?? -1,
      )
      if (at === undefined) {
        return -1
      }
      offset +=
        level + 1 === depth ? at : (this.summed(kind, level, path)[at] ?? 0)
    }
    return offset
  }

  /** The path of the subject at `position` under a counted `scope`. */
  pathAt(
    kind: RichSBOMSubjectKind,
    scope: readonly number[],
    position: number,
  ): number[] {
    const depth = RICH_SBOM_SUBJECT_PATHS[kind].length
    const path = [...scope]
    let left = position
    for (let level = scope.length; level < depth; level++) {
      const list = this.listed(kind, level, path)
      let at = left
      if (level + 1 < depth) {
        const sums = this.summed(kind, level, path)
        at = lastAtMost(sums, left)
        left -= sums[at] ?? 0
      }
      const node = list[at]
      if (node === undefined) {
        throw new Error(`No ${kind} at ${position} under [${scope.join()}]`)
      }
      path.push(node)
    }
    return path
  }

  /** Where each of a counted `path`'s positions falls among its siblings. */
  ranks(kind: RichSBOMSubjectKind, path: readonly number[]): number[] {
    return path.map(
      (node, level) =>
        this.indexIn(this.listed(kind, level, path)).get(node) ?? -1,
    )
  }

  /** The last positions of the subjects whose path is `prefix` and one more. */
  children(kind: RichSBOMSubjectKind, prefix: readonly number[]): List {
    return this.listed(kind, prefix.length, prefix)
  }

  childIndex(
    kind: RichSBOMSubjectKind,
    prefix: readonly number[],
  ): ReadonlyMap<number, number> {
    return this.indexIn(this.children(kind, prefix))
  }

  private async total(
    kind: RichSBOMSubjectKind,
    level: number,
    prefix: readonly number[],
  ): Promise<number> {
    const depth = RICH_SBOM_SUBJECT_PATHS[kind].length
    if (level === depth) {
      return 1
    }
    if (level + 1 === depth) {
      return (await this.list(kind, level, prefix)).length
    }
    const sums = await this.sumsOf(kind, level, prefix)
    return sums[sums.length - 1] ?? 0
  }

  // Under a prefix, the subjects before each child; keyed by the prefix's
  // last position, which alone fixes them.
  private async sumsOf(
    kind: RichSBOMSubjectKind,
    level: number,
    prefix: readonly number[],
  ): Promise<Float64Array> {
    const memo = this.sumsMemo(kind, level)
    const key = prefix[level - 1] ?? -1
    const known = memo.get(key)
    if (known) {
      return known
    }
    const list = await this.list(kind, level, prefix)
    const sums = new Float64Array(list.length + 1)
    const below = prefix.slice(0, level)
    for (const [at, node] of list.entries()) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      below[level] = node
      sums[at + 1] = sum(
        sums[at] ?? 0,
        await this.total(kind, level + 1, below),
      )
    }
    memo.set(key, sums)
    return sums
  }

  private summed(
    kind: RichSBOMSubjectKind,
    level: number,
    prefix: readonly number[],
  ): Float64Array {
    const sums = this.sumsMemo(kind, level).get(prefix[level - 1] ?? -1)
    if (!sums) {
      throw new Error(`[${prefix.slice(0, level).join()}] is not counted`)
    }
    return sums
  }

  private sumsMemo(
    kind: RichSBOMSubjectKind,
    level: number,
  ): Map<number, Float64Array> {
    let byLevel = this.sums.get(kind)
    if (!byLevel) {
      byLevel = []
      this.sums.set(kind, byLevel)
    }
    let memo = byLevel[level]
    if (!memo) {
      memo = new Map()
      byLevel[level] = memo
    }
    return memo
  }

  private indexIn(list: List): Map<number, number> {
    if (list === this.lastList) {
      return this.lastIndex
    }
    let index = this.indices.get(list)
    if (!index) {
      index = new Map()
      for (let at = 0; at < list.length; at++) {
        index.set(list[at] ?? -1, at)
      }
      this.indices.set(list, index)
    }
    this.lastList = list
    this.lastIndex = index
    return index
  }

  // Lists below the top are kept by the prefix's last position, which alone
  // fixes them, but a member's dependencies, which its workspace fixes too.
  private memoOf(
    kind: RichSBOMSubjectKind,
    level: number,
    prefix: readonly number[],
  ): Map<number, List> {
    switch (level) {
      case 1:
        return kind === 'producerPackage'
          ? this.producerPackageLists
          : this.workspaceLists
      case 2:
        return this.memberLists
      case 3: {
        if (kind !== 'memberDependency') {
          return this.groupLists
        }
        const workspace = prefix[1] ?? -1
        let byMember = this.memberDependencyLists.get(workspace)
        if (!byMember) {
          byMember = new Map()
          this.memberDependencyLists.set(workspace, byMember)
        }
        return byMember
      }
      default:
        return this.walks
    }
  }

  private async list(
    kind: RichSBOMSubjectKind,
    level: number,
    prefix: readonly number[],
  ): Promise<List> {
    if (level === 0) {
      return kind === 'package' ? this.graph.packages : this.graph.producers
    }
    const memo = this.memoOf(kind, level, prefix)
    const key = prefix[level - 1] ?? -1
    let list = memo.get(key)
    if (!list) {
      const graph = this.graph
      switch (level) {
        case 1:
          list =
            kind === 'producerPackage'
              ? await this.producerPackages(key)
              : Array.from(graph.workspaces(key))
          break
        case 2:
          list = Array.from(graph.members(key))
          break
        case 3:
          list =
            kind === 'memberDependency'
              ? await this.memberDependencies(prefix[1] ?? -1, key)
              : Array.from(graph.groups(key))
          break
        default:
          return this.walkOf(key)
      }
      memo.set(key, list)
    }
    return list
  }

  private listed(
    kind: RichSBOMSubjectKind,
    level: number,
    prefix: readonly number[],
  ): List {
    if (level === 0) {
      return kind === 'package' ? this.graph.packages : this.graph.producers
    }
    const list = this.memoOf(kind, level, prefix).get(prefix[level - 1] ?? -1)
    if (!list) {
      throw new Error(`[${prefix.slice(0, level).join()}] is not counted`)
    }
    return list
  }

  private async walkOf(group: number): Promise<List> {
    let walk = this.walks.get(group)
    if (!walk) {
      const { direct, replacements } = this.graph
      walk = await this.walk(direct(group), replacements(group))
      this.walks.set(group, walk)
    }
    return walk
  }

  // Members listing the same groups in one workspace share their list.
  private async memberDependencies(
    workspace: number,
    member: number,
  ): Promise<List> {
    const groups = Array.from(this.graph.groups(member))
    const key = `${workspace}|${groups.join()}`
    const known = this.unions.get(key)
    if (known) {
      return known
    }
    const lists: List[] = []
    for (const group of groups) {
      lists.push(await this.walkOf(group))
    }
    let unreached = this.unreachedWalks.get(workspace)
    if (!unreached) {
      unreached = await this.walk(this.graph.unreached(workspace), NONE)
      this.unreachedWalks.set(workspace, unreached)
    }
    lists.push(unreached)
    const union = await this.marked(async listed => {
      const union: number[] = []
      for (const list of lists) {
        this.meter.charge(list.length)
        for (const dependency of list) {
          if (shouldYieldEventLoop()) {
            await yieldEventLoop()
          }
          if (listed.mark(dependency)) {
            union.push(dependency)
          }
        }
      }
      return union
    })
    this.unions.set(key, union)
    return union
  }

  // Each walk marks what it reached with a turn of its own, in an array
  // no walk running beside it uses.
  private async marked<T>(
    use: (marks: { mark(node: number): boolean }) => Promise<T>,
  ): Promise<T> {
    const marks = this.marks.pop() ?? new Uint32Array(this.graph.size)
    const turn = ++this.turn
    try {
      return await use({
        mark: node => {
          if (marks[node] === turn) {
            return false
          }
          marks[node] = turn
          return true
        },
      })
    } finally {
      this.marks.push(marks)
    }
  }

  private walk(
    roots: ArrayLike<number>,
    replaced: ReadonlyMap<number, number>,
  ): Promise<List> {
    return this.marked(async seen => {
      const listed: number[] = []
      const stack: { children: ArrayLike<number>; next: number }[] = []
      const reach = (dependency: number) => {
        this.meter.charge(1)
        if (seen.mark(dependency)) {
          listed.push(dependency)
          stack.push({ children: this.graph.dependsOn(dependency), next: 0 })
        }
      }
      for (const dependency of Array.from(roots)) {
        reach(dependency)
        for (let top = stack.at(-1); top; top = stack.at(-1)) {
          if (shouldYieldEventLoop()) {
            await yieldEventLoop()
          }
          if (top.next === top.children.length) {
            stack.pop()
            continue
          }
          const child = top.children[top.next++] ?? -1
          reach(replaced.get(child) ?? child)
        }
      }
      return listed
    })
  }

  private producerPackages(producer: number): Promise<List> {
    const graph = this.graph
    return this.marked(async reached => {
      const packages = new Set<number>()
      const pending: number[] = []
      const reach = (dependencies: ArrayLike<number>) => {
        this.meter.charge(dependencies.length)
        for (const dependency of Array.from(dependencies)) {
          if (reached.mark(dependency)) {
            pending.push(dependency)
          }
        }
      }
      for (const workspace of Array.from(graph.workspaces(producer))) {
        reach(graph.unreached(workspace))
        for (const member of Array.from(graph.members(workspace))) {
          const pkg = graph.memberPackage(member)
          if (pkg !== undefined) {
            packages.add(pkg)
          }
          for (const group of Array.from(graph.groups(member))) {
            reach(graph.direct(group))
            for (const [from, to] of graph.replacements(group)) {
              reach([from, to])
            }
          }
        }
      }
      for (let dependency = pending.pop(); dependency !== undefined; ) {
        if (shouldYieldEventLoop()) {
          await yieldEventLoop()
        }
        const pkg = graph.dependencyPackage(dependency)
        if (pkg !== undefined) {
          packages.add(pkg)
        }
        reach(graph.dependsOn(dependency))
        dependency = pending.pop()
      }
      return [...packages].sort((x, y) => x - y)
    })
  }
}

/** `path` is reused: it is valid during its visit only. */
export function forEachRichSBOMSubject(
  graph: RichSBOMSubjectGraph,
  kind: RichSBOMSubjectKind,
  visit: (path: readonly number[]) => void,
): Promise<number> {
  return new RichSBOMSubjectIndex(graph).forEach(kind, visit)
}
