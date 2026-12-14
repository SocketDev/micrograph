import { engine } from '../engine/engine.js'
import { factsSBOMListFlags } from '../format/document.js'
import { GraphRecordError, engineError } from '../graph/graph-errors.js'
import { flatLists, listStarts, splitLists } from '../util/arrays.js'
import { canonicalJson, compareCodeUnits, inCanonicalOrder, refuseNonIJsonString } from '../util/canonical-json.js'

import type { FactsSBOMListFlags } from '../format/document.js'
import type { GraphBuilder, GraphBuilderInput } from '../graph/graph-builder.js'
import type { NativeLockfileWriter } from '../query/graph-query-native.js'
import type { FactsSBOMStore } from '../store/store.js'

/** A position's package, a stored node, or a member of the workspace, by key; with its flags. */
export type LockfileSubject = ({ readonly package: number } | { readonly member: string }) & FactsSBOMListFlags

export type LockfileGroup = {
  readonly name: string
  // Positions of the member's graph.
  readonly direct: readonly number[]
} & FactsSBOMListFlags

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

function flagsOf(bits: number): FactsSBOMListFlags {
  const has = (flag: LockfileFlag) => (bits & (1 << LOCKFILE_FLAGS.indexOf(flag))) !== 0
  return factsSBOMListFlags({ unresolved: has('unresolved'), incomplete: has('incomplete') })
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
    flags[at] = bitsOf(subject)
    if ('package' in subject) {
      nodes[at] = storedNode(subject.package, 'Package')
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

/** One reading of a document's element: what it lists, and whether more may exist or do. */
export type SingleMemberDependencies = {
  readonly dependsOn: readonly string[]
} & FactsSBOMListFlags

/** The document itself as the root member: its key, and the readings of its groups. */
export type SingleMemberDocumentRoot = { readonly key: string; readonly readings: readonly SingleMemberDependencies[] }

/** The root member: a package of the document, or the document itself. */
export type SingleMemberRoot = { readonly ref: string } | SingleMemberDocumentRoot

export type SingleMemberDocument = {
  readonly tool: string
  readonly source: string | undefined
  readonly run: string
  readonly group: string
  readonly root: SingleMemberRoot
  readonly refs: readonly string[]
  readonly idOf: (ref: string) => string
  // Distinct.
  readonly readings: (ref: string) => readonly SingleMemberDependencies[]
}

export type SingleMemberOverlays = {
  readonly store: FactsSBOMStore<string>
  atomically(write: () => undefined): void
}

function singleMemberGroupName(group: string, at: number): string {
  return at === 0 ? group : `${group}.${at + 1}`
}

function compareIds(x: readonly string[], y: readonly string[]): number {
  for (let at = 0; at < x.length && at < y.length; at++) {
    const order = compareCodeUnits(x[at] ?? '', y[at] ?? '')
    if (order) {
      return order
    }
  }
  return x.length - y.length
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
    const workspace = new LockfileWorkspace(store)
    const { member, graph } = workspaceOf(doc, packageAt)
    await workspace.addMember(member, graph)
    const written = await workspace.write(member.key)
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

function workspaceOf(
  doc: SingleMemberDocument,
  packageAt: (ref: string) => number,
): { member: LockfileMemberInput; graph: LockfileGraph } {
  // A format's dependencies have no order; a group's `direct` has one, so readings and what they list are put in one.
  const byId = (refs: readonly string[]) =>
    refs
      .map(ref => ({ ref, id: doc.idOf(ref) }))
      .sort((x, y) => compareCodeUnits(x.id, y.id))
      .map(({ ref }) => ref)
  const inOrder = (readings: readonly SingleMemberDependencies[]) =>
    readings.length < 2
      ? readings
      : readings
          .map(reading => ({ reading, ids: reading.dependsOn.map(doc.idOf).sort(compareCodeUnits) }))
          .sort((x, y) => bitsOf(x.reading) - bitsOf(y.reading) || compareIds(x.ids, y.ids))
          .map(({ reading }) => reading)
  const { root } = doc
  const [rootRef, rootKey, rootReadings] =
    'ref' in root ? [root.ref, doc.idOf(root.ref), inOrder(doc.readings(root.ref))] : [undefined, root.key, inOrder(root.readings)]
  if (!rootReadings.length) {
    throw new Error(`The root ${rootKey} has no reading`)
  }
  const starts = new Map<string, number>()
  // A ref of several readings takes as many positions from its start on.
  const several = new Map<number, number>()
  const subjects: LockfileSubject[] = []
  // Each position's reading's list, held until its children are known.
  const listed: (readonly string[])[] = []
  const startOf = (ref: string) => {
    let at = starts.get(ref)
    if (at === undefined) {
      at = subjects.length
      starts.set(ref, at)
      const subject = ref === rootRef ? { member: rootKey } : { package: packageAt(ref) }
      const stated = ref === rootRef ? rootReadings : inOrder(doc.readings(ref))
      if (stated.length !== 1) {
        if (!stated.length) {
          throw new Error(`${ref} has no reading`)
        }
        several.set(at, stated.length)
      }
      for (const reading of stated) {
        subjects.push({ ...subject, ...factsSBOMListFlags(reading) })
        listed.push(reading.dependsOn)
      }
    }
    return at
  }
  for (const ref of doc.refs) {
    if (ref !== rootRef) {
      startOf(ref)
    }
  }
  // Mapped, not pushed: the graph holds every list until written, so each is exactly sized.
  const positionsOf = (dependsOn: readonly string[]) => {
    const firsts = dependsOn.map(startOf)
    if (!several.size) {
      return firsts
    }
    let length = 0
    for (const at of firsts) {
      length += several.get(at) ?? 1
    }
    if (length === firsts.length) {
      return firsts
    }
    const positions = new Array<number>(length)
    let next = 0
    for (const at of firsts) {
      for (let offset = 0, count = several.get(at) ?? 1; offset < count; offset++) {
        positions[next++] = at + offset
      }
    }
    return positions
  }
  const groups = rootReadings.map((reading, at) => ({
    name: singleMemberGroupName(doc.group, at),
    ...factsSBOMListFlags(reading),
    direct: positionsOf(byId(reading.dependsOn)),
  }))
  const children: number[][] = []
  // Visits the root's positions too when a dependency adds them.
  for (let at = 0; at < listed.length; at++) {
    children[at] = positionsOf(listed[at] ?? [])
  }
  return {
    member: {
      key: rootKey,
      ...(rootRef === undefined ? {} : { package: packageAt(rootRef) }),
      groups,
    },
    graph: lockfileGraph(subjects, children),
  }
}

export type SingleMemberPackage = {
  readonly node: number
  readonly readings: readonly SingleMemberDependencies[]
}

export type SingleMemberGraph = {
  // The root member's package's id, unless it is the document.
  readonly root: string | undefined
  // Each reading's `dependsOn` by id.
  readonly packages: ReadonlyMap<string, SingleMemberPackage>
}

export function packageIdOf<P>(store: FactsSBOMStore<P>, node: number, unwritable: (message: string) => never): string {
  const id = store.kindOf(node) === 'package' ? store.identity(node, 'id') : undefined
  return id ?? unwritable(`Node ${node} is not a package`)
}

/** Of a subject's claims (§8 Claims), the one a document holding one value writes: the first by canonical JSON. */
export function firstClaim<T>(claims: readonly T[]): T | undefined {
  if (claims.length < 2) {
    return claims[0]
  }
  return inCanonicalOrder(claims)[0]
}

function readingText({ dependsOn, unresolved, incomplete }: SingleMemberDependencies): string {
  return canonicalJson([[...dependsOn].sort(compareCodeUnits), unresolved === true, incomplete === true])
}

/** Whether `x` and `y` hold the same readings, in any order. */
export function sameReadings(x: readonly SingleMemberDependencies[], y: readonly SingleMemberDependencies[]): boolean {
  const xs = new Set(x.map(readingText))
  const ys = new Set(y.map(readingText))
  return xs.size === ys.size && [...xs].every(text => ys.has(text))
}

/**
 * Reads the workspace `addSingleMemberProducer` writes, its root a package or
 * `document`, refusing any other shape.
 */
export async function singleMemberGraph<P>(
  store: FactsSBOMStore<P>,
  producer: number,
  group: string,
  document: SingleMemberDocumentRoot,
  unwritable: (message: string) => never,
): Promise<SingleMemberGraph> {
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
  const stored = store.readStored(producer)
  const [workspace] = stored.kind === 'producer' ? stored.workspaces : []
  const held = workspace === undefined ? undefined : store.readStored(workspace)
  const member = held?.kind === 'workspace' ? store.readStored(held.root) : undefined
  if (member?.kind !== 'member') {
    return unwritable(`Producer ${producer} has no root member`)
  }
  const root = member.package === undefined ? undefined : packageIdOf(store, member.package, unwritable)
  const ids = new Map<number, string>()
  const idOf = (node: number) => {
    let id = ids.get(node)
    if (id === undefined) {
      id = packageIdOf(store, node, unwritable)
      ids.set(node, id)
    }
    return id
  }
  const packages = new Map<string, { node: number; readings: SingleMemberDependencies[] }>()
  const documentReadings: SingleMemberDependencies[] = []
  for (const [at, node] of read.packages.entries()) {
    const dependsOn = read.dependsOn.subarray(read.dependsOnStarts[at], read.dependsOnStarts[at + 1])
    const reading = { ...flagsOf(read.flags[at] ?? 0), dependsOn: Array.from(dependsOn, idOf).sort(compareCodeUnits) }
    if (node < 0) {
      documentReadings.push(reading)
      continue
    }
    const id = idOf(node)
    const known = packages.get(id)
    if (known) {
      known.readings.push(reading)
    } else {
      packages.set(id, { node, readings: [reading] })
    }
  }
  if (root === undefined && (member.key !== document.key || !sameReadings(documentReadings, document.readings))) {
    return unwritable(`The root member ${member.key} is neither a package nor the document`)
  }
  return { root, packages }
}
