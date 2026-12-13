import { engine } from '../engine/engine.js'
import { microSBOMListFlags } from '../format/document.js'
import { GraphRecordError, engineError } from '../graph/graph-errors.js'
import { flatLists, listStarts, splitLists } from '../util/arrays.js'
import { compareCodeUnits, refuseNonIJsonString } from '../util/canonical-json.js'

import type { MicroSBOMListFlags } from '../format/document.js'
import type { GraphBuilder, GraphBuilderInput } from '../graph/graph-builder.js'
import type { NativeLockfileWriter } from '../query/graph-query-native.js'
import type { MicroSBOMStore } from '../store/store.js'

/** A position's package, a stored node, with its flags; or a member of the workspace, by key. */
export type LockfileSubject = ({ readonly package: number } & MicroSBOMListFlags) | { readonly member: string }

export type LockfileGroup = {
  readonly name: string
  // Positions of the member's graph.
  readonly direct: readonly number[]
} & MicroSBOMListFlags

export type LockfileMemberInput = {
  readonly key: string
  readonly package?: number
  readonly groups: readonly LockfileGroup[]
}

export type LockfileGraph = {
  readonly subjects: Int32Array
  readonly keys: string[]
  // Per position, a bit per flag in `LOCKFILE_FLAGS`' order.
  readonly flags: Uint32Array
  readonly childStart: Uint32Array
  readonly children: Uint32Array
}

const NOW_ITEMS = 1 << 13

type Flags = { readonly unresolved?: boolean; readonly incomplete?: boolean }

type LockfileFlag = 'unresolved' | 'incomplete'

const LOCKFILE_FLAGS: readonly LockfileFlag[] = ['unresolved', 'incomplete']

function bitsOf(flags: Flags): number {
  return LOCKFILE_FLAGS.reduce((bits, flag, bit) => (flags[flag] ? bits | (1 << bit) : bits), 0)
}

function flagsOf(bits: number): MicroSBOMListFlags {
  const has = (flag: LockfileFlag) => (bits & (1 << LOCKFILE_FLAGS.indexOf(flag))) !== 0
  return microSBOMListFlags({ unresolved: has('unresolved'), incomplete: has('incomplete') })
}

function storedNode(node: number, what: string): number {
  if (!Number.isInteger(node) || node < 0 || node > 0x7fffffff) {
    throw new Error(`${what} ${node} is no stored node`)
  }
  return node
}

/** A member's graph: each position's subject, and the positions it depends on. */
export function lockfileGraph(subjects: readonly LockfileSubject[], children: readonly (readonly number[])[]): LockfileGraph {
  const keys: string[] = []
  const keyAt = new Map<string, number>()
  const flags = new Uint32Array(subjects.length)
  const nodes = new Int32Array(subjects.length)
  for (const [at, subject] of subjects.entries()) {
    if ('package' in subject) {
      nodes[at] = storedNode(subject.package, 'Package')
      flags[at] = bitsOf(subject)
      continue
    }
    refuseNonIJsonString(subject.member)
    let key = keyAt.get(subject.member)
    if (key === undefined) {
      key = keys.push(subject.member) - 1
      keyAt.set(subject.member, key)
    }
    nodes[at] = ~key
  }
  const childStart = listStarts(children)
  return { subjects: nodes, keys, flags, childStart, children: flatLists(children, childStart) }
}

export type LockfileMember = {
  // Per declaration, the dependency ids it is read as, for `LockfileWritten.dependency`.
  readonly declarations: number[][]
  // Per group, each asked position's dependency id, or -1 where the group's tree does not reach it.
  readonly uses: number[][]
}

export type LockfileWritten = {
  readonly workspace: number
  readonly members: number[]
  // Per member, its groups' nodes.
  readonly groups: number[][]
  dependency(id: number): number
}

/**
 * A workspace's members, written in lockfile form (§5) as one batch: their dependencies,
 * replacements and groups, the members and the workspace.
 */
export class LockfileWorkspace<Kind extends string, Input, Stored extends GraphBuilderInput> {
  private readonly writer: NativeLockfileWriter
  // Calls run in call order, as the writer takes one at a time.
  private queue: Promise<unknown> = Promise.resolve()

  constructor(private readonly store: GraphBuilder<Kind, Input, Stored>) {
    try {
      this.writer = new (engine().NativeLockfileWriter)(store.native, [...LOCKFILE_FLAGS])
    } catch (error) {
      throw engineError(error, (rule, message) => new GraphRecordError(rule, message))
    }
  }

  private queued<T>(call: () => Promise<T>): Promise<T> {
    const next = this.queue.then(call)
    this.queue = next.catch(() => undefined)
    return next
  }

  addMember(
    member: LockfileMemberInput,
    graph: LockfileGraph,
    declarations: readonly number[] = [],
    asked: readonly number[] = [],
  ): Promise<LockfileMember> {
    return this.queued(async () => {
      refuseNonIJsonString(member.key)
      for (const { name } of member.groups) {
        refuseNonIJsonString(name)
      }
      const directs = member.groups.map(({ direct }) => direct)
      const input = {
        key: member.key,
        ...(member.package === undefined ? {} : { package: storedNode(member.package, 'Package') }),
        groupNames: member.groups.map(({ name }) => name),
        groupFlags: Uint32Array.from(member.groups, bitsOf),
        directStarts: listStarts(directs),
        direct: flatLists(directs),
        subjects: graph.subjects,
        keys: graph.keys,
        flags: graph.flags,
        childStarts: graph.childStart,
        children: graph.children,
        declarations: Uint32Array.from(declarations),
        asked: Uint32Array.from(asked),
      }
      // A small member is added sooner here than through a trip to the threadpool.
      const added =
        graph.subjects.length + graph.children.length <= NOW_ITEMS
          ? this.store.engineNow(() => this.writer.addMemberNow(input))
          : await this.store.engine(this.writer.addMember(input))
      return {
        declarations: splitLists(added.declarationStarts, added.declarations),
        uses: directs.map((_, group) => Array.from(added.uses.subarray(group * asked.length, (group + 1) * asked.length))),
      }
    })
  }

  /** Writes the workspace rooted at the member keyed `root`. */
  commit(root: string): Promise<LockfileWritten> {
    return this.queued(() => this.store.exclusively('committing a batch', () => this.write(root)))
  }

  /** @internal Within the store's `exclusively`. */
  async write(root: string): Promise<LockfileWritten> {
    refuseNonIJsonString(root)
    const written = await this.store.engine(this.writer.commit(this.store.native, root))
    this.store.settle()
    const { dependencies } = written
    return {
      workspace: written.workspace,
      members: Array.from(written.members),
      groups: splitLists(written.groupStarts, written.groups),
      dependency: id => {
        const node = dependencies[id] ?? -1
        if (node < 0) {
          throw new Error(`No dependency stands for id ${id}`)
        }
        return node
      },
    }
  }
}

export type SingleMemberDependencies = {
  readonly dependsOn: readonly string[]
} & MicroSBOMListFlags

export type SingleMemberDocument = {
  readonly tool: string
  readonly source: string | undefined
  readonly run: string
  readonly group: string
  readonly root: string
  readonly refs: readonly string[]
  readonly idOf: (ref: string) => string
  readonly dependencies: (ref: string) => SingleMemberDependencies
}

export type SingleMemberOverlays = {
  readonly store: MicroSBOMStore<string>
  atomically(write: () => undefined): void
}

/**
 * Adds the document as one producer, and the values `state` states of its
 * nodes, in one write.
 */
export function addSingleMemberProducer(
  overlays: SingleMemberOverlays,
  doc: SingleMemberDocument,
  state: (producer: number, packageAt: (ref: string) => number) => undefined,
): Promise<number> {
  const { store } = overlays
  return store.exclusively('committing a batch', async () => {
    const byId = new Map<string, number>()
    const packageOf = new Map<string, number>()
    for (const ref of doc.refs) {
      const id = doc.idOf(ref)
      let pkg = byId.get(id)
      if (pkg === undefined) {
        pkg = store.addWithin({ kind: 'package', id })
        byId.set(id, pkg)
      }
      packageOf.set(ref, pkg)
    }
    const packageAt = (ref: string) => {
      const pkg = packageOf.get(ref)
      if (pkg === undefined) {
        throw new Error(`No package ${ref}`)
      }
      return pkg
    }
    const rootKey = doc.idOf(doc.root)
    const positions = new Map<string, number>()
    const subjects: LockfileSubject[] = []
    const position = (ref: string) => {
      let at = positions.get(ref)
      if (at === undefined) {
        at = subjects.length
        positions.set(ref, at)
        subjects.push(
          ref === doc.root
            ? { member: rootKey }
            : { package: packageAt(ref), ...microSBOMListFlags(doc.dependencies(ref)) },
        )
      }
      return at
    }
    for (const ref of doc.refs) {
      if (ref !== doc.root) {
        position(ref)
      }
    }
    const rootDependencies = doc.dependencies(doc.root)
    // A format's dependencies have no order; a group's `direct` has one.
    const direct = rootDependencies.dependsOn
      .map(ref => ({ ref, id: doc.idOf(ref) }))
      .sort((x, y) => compareCodeUnits(x.id, y.id))
      .map(({ ref }) => position(ref))
    const children: number[][] = []
    // Visits the root's position too when a dependency adds it.
    for (const [ref, at] of positions) {
      children[at] = ref === doc.root ? [] : doc.dependencies(ref).dependsOn.map(position)
    }
    const workspace = new LockfileWorkspace(store)
    await workspace.addMember(
      {
        key: rootKey,
        package: packageAt(doc.root),
        groups: [{ name: doc.group, ...microSBOMListFlags(rootDependencies), direct }],
      },
      lockfileGraph(subjects, children),
    )
    const written = await workspace.write(rootKey)
    const producer = store.addWithin({
      kind: 'producer',
      tool: doc.tool,
      ...(doc.source === undefined ? {} : { source: doc.source }),
      run: doc.run,
      workspaces: [written.workspace],
    })
    overlays.atomically(() => {
      state(producer, packageAt)
    })
    return producer
  })
}

export type SingleMemberPackage = {
  readonly node: number
  readonly dependencies: SingleMemberDependencies
}

export function packageIdOf<P>(store: MicroSBOMStore<P>, node: number, unwritable: (message: string) => never): string {
  const id = store.kindOf(node) === 'package' ? store.identity(node, 'id') : undefined
  return id ?? unwritable(`Node ${node} is not a package`)
}

/** The value of `values`, as a document holding one writes it; refuses several claims (§8 Claims). */
export function singleClaim<T>(values: readonly T[], what: string, refuse: (message: string) => never): T | undefined {
  return values.length > 1 ? refuse(`${what} has ${values.length} claims`) : values[0]
}

/** By package id: the root member's package first, then walk order. */
export async function singleMemberGraph<P>(
  store: MicroSBOMStore<P>,
  producer: number,
  group: string,
  unwritable: (message: string) => never,
): Promise<{ root: string; packages: ReadonlyMap<string, SingleMemberPackage> }> {
  if (!Number.isInteger(producer) || store.kindOf(producer) !== 'producer') {
    return unwritable(`Node ${producer} is not a producer`)
  }
  // Called once a promise is there to take a refusal the engine throws at once.
  const read = await store.engine(
    Promise.resolve().then(() => engine().singleMemberGraphOf(store.native, producer, group, [...LOCKFILE_FLAGS])),
  )
  if (read.unwritable !== undefined) {
    return unwritable(read.unwritable)
  }
  const ids = new Map(Array.from(read.packages, node => [node, packageIdOf(store, node, unwritable)]))
  const idOf = (node: number) => ids.get(node) ?? unwritable(`Node ${node} is not a package of the graph`)
  const packages = new Map<string, SingleMemberPackage>()
  for (const [at, node] of read.packages.entries()) {
    const dependsOn = read.dependsOn.subarray(read.dependsOnStarts[at], read.dependsOnStarts[at + 1])
    packages.set(idOf(node), {
      node,
      dependencies: {
        ...flagsOf(read.flags[at] ?? 0),
        dependsOn: Array.from(dependsOn, idOf),
      },
    })
  }
  const [root] = packages.keys()
  return root === undefined ? unwritable(`Producer ${producer} has no root package`) : { root, packages }
}
