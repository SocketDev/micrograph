import {
  RECURSION_DEPTH,
  canonicalJson,
  compareCodeUnits,
} from '../util/canonical-json.js'
import {
  RICH_SBOM_FORMAT,
  RICH_SBOM_SPEC,
  RICH_SBOM_VERSION,
  richSBOMRole,
  richSBOMSlot,
} from './document.js'
import { graphScopedSpec } from '../overlay/overlay-registry.js'
import {
  forEachGraphSubject,
  storeSubjectGraph,
} from '../overlay/subject-index.js'
import { shouldYieldEventLoop, yieldEventLoop } from '../util/yield.js'

import type { RichSBOMKind, RichSBOMRoles } from './document.js'
import type { RichSBOMOverlays } from '../overlay/overlay.js'
import type {
  GraphOverlayName,
  RichSBOMSubjectKind,
} from '../overlay/overlay-registry.js'
import type { RichSBOMNumbering, RichSBOMStore } from '../store/store.js'
import type { GraphSubjectGraph } from '../overlay/subject-index.js'

const MACROGRAPH_ENCODING = 'macrograph'

export type RichSBOMMacrographOverlays = { [name: string]: unknown }

export type RichSBOMMacrographPackage = { id: string }

export type RichSBOMMacrographPackageValues = {
  package: RichSBOMMacrographPackage
  overlays: RichSBOMMacrographOverlays
}

export type RichSBOMMacrographDependencyValues = {
  dependency: number
  overlays: RichSBOMMacrographOverlays
}

export type RichSBOMMacrographReplacement = { from: number; to: number }

export type RichSBOMMacrographDependency =
  | { member: string; dependsOn?: number[] }
  | { package: RichSBOMMacrographPackage; dependsOn?: number[] }
  | { package: RichSBOMMacrographPackage; unresolved: true }

export type RichSBOMMacrographDependencyGroup = {
  name: string
  direct?: number[]
  replacements?: RichSBOMMacrographReplacement[]
  overlays?: RichSBOMMacrographOverlays
  uses?: RichSBOMMacrographDependencyValues[]
}

export type RichSBOMMacrographMember = {
  key: string
  package?: RichSBOMMacrographPackage
  dependencyGroups?: RichSBOMMacrographDependencyGroup[]
  overlays?: RichSBOMMacrographOverlays
  dependencies?: RichSBOMMacrographDependencyValues[]
}

export type RichSBOMMacrographWorkspace = {
  root: string
  members: RichSBOMMacrographMember[]
  dependencies?: RichSBOMMacrographDependency[]
  unreached?: number[]
  overlays?: RichSBOMMacrographOverlays
}

export type RichSBOMMacrographProducer = {
  tool: string
  source?: string
  workspaces: RichSBOMMacrographWorkspace[]
  overlays?: RichSBOMMacrographOverlays
  packages?: RichSBOMMacrographPackageValues[]
}

export type RichSBOMMacrograph = {
  format: typeof RICH_SBOM_FORMAT
  encoding: typeof MACROGRAPH_ENCODING
  version: typeof RICH_SBOM_VERSION
  producers: RichSBOMMacrographProducer[]
  packages?: RichSBOMMacrographPackageValues[]
}

/** The macrograph of §3a, which no reader parses back. */
export async function richSBOMMacrograph<P, Values>(
  overlays: RichSBOMOverlays<P, Values>,
): Promise<RichSBOMMacrograph> {
  const { store } = overlays
  const numbering = await store.numbering()
  const graph = storeSubjectGraph(store, numbering)
  const view = treeView(graph)
  const writer = new MacrographWriter(
    store,
    numbering,
    view,
    await subjectValues(overlays, graph, numbering),
  )
  const producers: RichSBOMMacrographProducer[] = []
  for (const producer of view.producers) {
    producers.push(await writer.producer(producer))
  }
  const packages = writer.packageValues('package', [])
  return {
    format: RICH_SBOM_FORMAT,
    encoding: MACROGRAPH_ENCODING,
    version: RICH_SBOM_VERSION,
    producers,
    ...(packages.length ? { packages } : {}),
  }
}

// By subject kind, by the subject's path without its last position, by that
// position.
type SubjectValues = Map<
  string,
  Map<string, Map<number, RichSBOMMacrographOverlays>>
>

async function subjectValues<P, Values>(
  overlays: RichSBOMOverlays<P, Values>,
  graph: GraphSubjectGraph,
  numbering: RichSBOMNumbering,
): Promise<SubjectValues> {
  type Named = { name: GraphOverlayName<Values>; repeatable: boolean }
  const names = new Map<string, Named[]>()
  for (const name of overlays.writtenNames) {
    const { subject, repeatable } = graphScopedSpec(overlays.registry, name)
    const ofKind = names.get(subject) ?? []
    ofKind.push({ name, repeatable })
    names.set(subject, ofKind)
  }
  const values: SubjectValues = new Map()
  for (const [kind, ofKind] of names) {
    const byPrefix = new Map<string, Map<number, RichSBOMMacrographOverlays>>()
    values.set(kind, byPrefix)
    const written = new Map(ofKind.map(({ name }) => [name, 0]))
    await forEachGraphSubject(RICH_SBOM_SPEC, graph, kind, path => {
      const nodes = path.map(position => numbering.node(position))
      const found: RichSBOMMacrographOverlays = {}
      for (const { name, repeatable } of ofKind) {
        const value = repeatable
          ? overlays.all(name, nodes)
          : overlays.get(name, nodes)
        const absent = Array.isArray(value)
          ? repeatable && value.length === 0
          : value === undefined
        if (absent) {
          continue
        }
        // Assigning would set the prototype of an overlay named `__proto__`.
        Object.defineProperty(found, name, {
          value,
          enumerable: true,
          writable: true,
          configurable: true,
        })
        written.set(name, (written.get(name) ?? 0) + 1)
      }
      if (Object.keys(found).length === 0) {
        return
      }
      const prefix = path.slice(0, -1).join(',')
      let byLast = byPrefix.get(prefix)
      if (!byLast) {
        byLast = new Map()
        byPrefix.set(prefix, byLast)
      }
      byLast.set(path.at(-1) ?? -1, found)
    })
    for (const [name, count] of written) {
      if (count !== overlays.size(name)) {
        throw new Error(
          `Overlay ${name} has ${overlays.size(name) - count} values for subjects the document has no ${kind} for`,
        )
      }
    }
  }
  return values
}

const SPEC = RICH_SBOM_SPEC

const WORKSPACE_ROOT = richSBOMSlot('workspace', 'root')

type TreeView = {
  readonly size: number
  readonly producers: readonly number[]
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

// This macrograph is a view of Rich SBOM's own kinds, so it names them.
function treeView(graph: GraphSubjectGraph): TreeView {
  const walk = SPEC.walks.get('group')
  if (!walk) {
    throw new Error('The spec has no group walk')
  }
  const of = <Kind extends RichSBOMKind>(
    kind: Kind,
    role: RichSBOMRoles[Kind],
  ) => {
    const at = richSBOMRole(kind, role)
    return (node: number) => graph.targets(node, at)
  }
  const kind = (name: RichSBOMKind) => SPEC.kindIndex.get(name) ?? -1
  const memberPackage = of('member', 'package')
  const subject = of('dependency', 'subject')
  const pkg = kind('package')
  return {
    size: graph.size,
    producers: graph.block(kind('producer')),
    workspaces: of('producer', 'workspaces'),
    members: of('workspace', 'members'),
    unreached: of('workspace', 'unreached'),
    memberPackage: member => memberPackage(member)[0],
    groups: of('member', 'dependencyGroups'),
    direct: of('dependencyGroup', 'direct'),
    replacements: group => graph.rewrites(group, walk),
    dependsOn: of('dependency', 'dependsOn'),
    dependencyPackage: dependency => {
      const [target] = Array.from(subject(dependency))
      return target !== undefined && graph.kindOf(target) === pkg
        ? target
        : undefined
    },
  }
}
// Both dependency forms keep their package or member in this slot.
const DEPENDENCY_SUBJECT = richSBOMSlot('dependency', 'package')

class MacrographWriter<P> {
  private readonly reachedIn: Uint32Array
  private turn = 0

  constructor(
    private readonly store: RichSBOMStore<P>,
    private readonly numbering: RichSBOMNumbering,
    private readonly graph: TreeView,
    private readonly values: SubjectValues,
  ) {
    this.reachedIn = new Uint32Array(graph.size)
  }

  async producer(at: number): Promise<RichSBOMMacrographProducer> {
    const tool = this.required(at, 'tool')
    const source = this.identity(at, 'source')
    const workspaces: RichSBOMMacrographWorkspace[] = []
    for (const workspace of Array.from(this.graph.workspaces(at))) {
      workspaces.push(await this.workspace([at], workspace))
    }
    const overlays = this.overlaysOf('producer', [], at)
    const packages = this.packageValues('producerPackage', [at])
    return {
      tool,
      ...(source === undefined ? {} : { source }),
      workspaces,
      ...(overlays ? { overlays } : {}),
      ...(packages.length ? { packages } : {}),
    }
  }

  packageValues(
    kind: 'package' | 'producerPackage',
    prefix: readonly number[],
  ): RichSBOMMacrographPackageValues[] {
    return [...this.under(kind, prefix)]
      .sort(([x], [y]) => x - y)
      .map(([pkg, overlays]) => ({ package: this.package(pkg), overlays }))
  }

  private async workspace(
    prefix: readonly number[],
    at: number,
  ): Promise<RichSBOMMacrographWorkspace> {
    const path = [...prefix, at]
    const members = Array.from(this.graph.members(at))
    const keys = new Map(
      members.map(member => [member, this.required(member, 'key')]),
    )
    const order = await this.reached(at, members)
    const local = new Map(order.map((dependency, index) => [dependency, index]))
    const localOf = (dependency: number) => {
      const index = local.get(dependency)
      if (index === undefined) {
        throw new Error(`Dependency ${dependency} is not in workspace ${at}`)
      }
      return index
    }
    const dependencies: RichSBOMMacrographDependency[] = []
    for (const dependency of order) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const dependsOn = Array.from(this.graph.dependsOn(dependency), localOf)
      const rest = dependsOn.length ? { dependsOn } : {}
      const pkg = this.graph.dependencyPackage(dependency)
      if (pkg !== undefined) {
        const unresolved = this.store.isUnresolved(
          this.numbering.node(dependency),
        )
        dependencies.push({
          package: this.package(pkg),
          ...(unresolved ? { unresolved: true } : rest),
        })
        continue
      }
      const member = this.target(dependency, DEPENDENCY_SUBJECT)
      const key = keys.get(member)
      if (key === undefined) {
        throw new Error(
          `W3b: dependency ${dependency} names member ${member}, not of workspace ${at}`,
        )
      }
      dependencies.push({ member: key, ...rest })
    }
    const root = keys.get(this.target(at, WORKSPACE_ROOT))
    if (root === undefined) {
      throw new Error(`W3: workspace ${at}'s root is not its member`)
    }
    const unreached = Array.from(this.graph.unreached(at), localOf)
    const overlays = this.overlaysOf('workspace', prefix, at)
    return {
      root,
      members: members.map(member => this.member(path, member, localOf)),
      ...(dependencies.length ? { dependencies } : {}),
      ...(unreached.length ? { unreached } : {}),
      ...(overlays ? { overlays } : {}),
    }
  }

  // In document order: children first, except within a cycle.
  private async reached(
    workspace: number,
    members: readonly number[],
  ): Promise<number[]> {
    const turn = ++this.turn
    const reached: number[] = []
    const reach = (dependencies: ArrayLike<number>) => {
      for (const dependency of Array.from(dependencies)) {
        if (this.reachedIn[dependency] !== turn) {
          this.reachedIn[dependency] = turn
          reached.push(dependency)
        }
      }
    }
    reach(this.graph.unreached(workspace))
    for (const member of members) {
      for (const group of Array.from(this.graph.groups(member))) {
        reach(this.graph.direct(group))
        for (const [from, to] of this.graph.replacements(group)) {
          reach([from, to])
        }
      }
    }
    for (let next = 0; next < reached.length; next++) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      reach(this.graph.dependsOn(reached[next] ?? -1))
    }
    return reached.sort((x, y) => x - y)
  }

  private member(
    prefix: readonly number[],
    at: number,
    localOf: (dependency: number) => number,
  ): RichSBOMMacrographMember {
    const path = [...prefix, at]
    const pkg = this.graph.memberPackage(at)
    const dependencyGroups = Array.from(this.graph.groups(at), group =>
      this.group(path, group, localOf),
    )
    const overlays = this.overlaysOf('member', prefix, at)
    const dependencies = this.dependencyValues(
      'memberDependency',
      path,
      localOf,
    )
    return {
      key: this.required(at, 'key'),
      ...(pkg === undefined ? {} : { package: this.package(pkg) }),
      ...(dependencyGroups.length ? { dependencyGroups } : {}),
      ...(overlays ? { overlays } : {}),
      ...(dependencies.length ? { dependencies } : {}),
    }
  }

  private group(
    prefix: readonly number[],
    at: number,
    localOf: (dependency: number) => number,
  ): RichSBOMMacrographDependencyGroup {
    const path = [...prefix, at]
    const direct = Array.from(this.graph.direct(at), localOf)
    const replacements = Array.from(
      this.graph.replacements(at),
      ([from, to]) => ({ from: localOf(from), to: localOf(to) }),
    ).sort((x, y) => x.from - y.from)
    const overlays = this.overlaysOf('group', prefix, at)
    const uses = this.dependencyValues('use', path, localOf)
    return {
      name: this.required(at, 'name'),
      ...(direct.length ? { direct } : {}),
      ...(replacements.length ? { replacements } : {}),
      ...(overlays ? { overlays } : {}),
      ...(uses.length ? { uses } : {}),
    }
  }

  private dependencyValues(
    kind: 'use' | 'memberDependency',
    prefix: readonly number[],
    localOf: (dependency: number) => number,
  ): RichSBOMMacrographDependencyValues[] {
    return [...this.under(kind, prefix)]
      .map(([dependency, overlays]) => ({
        dependency: localOf(dependency),
        overlays,
      }))
      .sort((x, y) => x.dependency - y.dependency)
  }

  private package(at: number): RichSBOMMacrographPackage {
    return { id: this.required(at, 'id') }
  }

  private identity(at: number, field: string): string | undefined {
    return this.store.identity(this.numbering.node(at), field)
  }

  private required(at: number, field: string): string {
    const value = this.identity(at, field)
    if (value === undefined) {
      throw new Error(`Record ${at} has no ${field}`)
    }
    return value
  }

  private target(at: number, slot: number): number {
    const [target] = this.store.targetsOf(this.numbering.node(at), slot)
    if (target === undefined) {
      throw new Error(`Record ${at} has no edge in slot ${slot}`)
    }
    return this.numbering.position(target)
  }

  private overlaysOf(
    kind: RichSBOMSubjectKind,
    prefix: readonly number[],
    at: number,
  ): RichSBOMMacrographOverlays | undefined {
    return this.under(kind, prefix).get(at)
  }

  private under(
    kind: RichSBOMSubjectKind,
    prefix: readonly number[],
  ): ReadonlyMap<number, RichSBOMMacrographOverlays> {
    return this.values.get(kind)?.get(prefix.join(',')) ?? new Map()
  }
}

const WIDTH = 80

/**
 * JSON, each object and list on one line where it fits in 80 columns or is
 * nested too deep to indent. Overlay values have their members in code-unit
 * order, whatever order the host gave them in.
 */
export function macrographText(macrograph: RichSBOMMacrograph): string {
  const out: string[] = []
  layOut(macrograph, false, '', 0, 0, 0, out)
  out.push('\n')
  return out.join('')
}

// A JS object lists integer-like keys first, so only the writer can put
// members in code-unit order.
function sortsBelow(sorted: boolean, name: string | undefined): boolean {
  return sorted || name === 'overlays'
}

// `before` and `after` are the columns the line holds around the value.
function layOut(
  value: unknown,
  sorted: boolean,
  indent: string,
  before: number,
  after: number,
  depth: number,
  out: string[],
): void {
  if (typeof value !== 'object' || value === null) {
    out.push(canonicalJson(value))
    return
  }
  if (depth === RECURSION_DEPTH) {
    out.push(deepLine(value, sorted))
    return
  }
  const flat = oneLine(value, sorted, WIDTH - indent.length - before - after)
  if (flat !== undefined) {
    out.push(flat)
    return
  }
  const inner = `${indent}  `
  const entries = membersOf(value, sorted)
  const isList = Array.isArray(value)
  if (!entries.length) {
    out.push(isList ? '[]' : '{}')
    return
  }
  out.push(isList ? '[' : '{')
  for (const [at, [name, member]] of entries.entries()) {
    const key = name === undefined ? '' : `${canonicalJson(name)}: `
    const comma = at < entries.length - 1 ? 1 : 0
    out.push(at ? ',\n' : '\n', inner, key)
    const below = sortsBelow(sorted, name)
    layOut(member, below, inner, key.length, comma, depth + 1, out)
  }
  out.push('\n', indent, isList ? ']' : '}')
}

// A list's elements have no name.
function membersOf(
  value: object,
  sorted: boolean,
): [string | undefined, unknown][] {
  if (Array.isArray(value)) {
    const elements: unknown[] = value
    return elements.map(element => [undefined, element])
  }
  const entries = Object.entries(value).filter(([, member]) => {
    return member !== undefined
  })
  return sorted ? entries.sort(([x], [y]) => compareCodeUnits(x, y)) : entries
}

// Stops at `room`, so laying out a large document stays linear.
function oneLine(
  value: unknown,
  sorted: boolean,
  room: number,
): string | undefined {
  if (typeof value !== 'object' || value === null) {
    const text = canonicalJson(value)
    return text.length <= room ? text : undefined
  }
  if (room < 2) {
    return undefined
  }
  const isList = Array.isArray(value)
  let text = ''
  let used = isList ? 2 : 4
  const add = (name: string | undefined, member: unknown) => {
    const key = name === undefined ? '' : `${canonicalJson(name)}: `
    const lead = (text ? ', ' : '') + key
    const left = room - used - lead.length
    const written = oneLine(member, sortsBelow(sorted, name), left)
    if (written === undefined) {
      return false
    }
    text += lead + written
    used += lead.length + written.length
    return true
  }
  if (isList) {
    const elements: unknown[] = value
    for (const element of elements) {
      if (!add(undefined, element)) {
        return undefined
      }
    }
    return `[${text}]`
  }
  for (const [name, member] of membersOf(value, sorted)) {
    if (!add(name, member)) {
      return undefined
    }
  }
  return text ? `{ ${text} }` : '{}'
}

type LineFrame = {
  readonly value: object
  readonly entries: readonly [string | undefined, unknown][]
  readonly sorted: boolean
  readonly isList: boolean
  at: number
}

// The one-line form `oneLine` writes, however long.
function deepLine(root: object, sorted: boolean): string {
  const out: string[] = []
  const stack: LineFrame[] = []
  const onPath = new Set<object>()
  const open = (value: object, sorted: boolean) => {
    if (onPath.has(value)) {
      throw new TypeError('A JSON value contains itself')
    }
    const entries = membersOf(value, sorted)
    const isList = Array.isArray(value)
    if (!entries.length) {
      out.push(isList ? '[]' : '{}')
      return
    }
    out.push(isList ? '[' : '{ ')
    onPath.add(value)
    stack.push({ value, entries, sorted, isList, at: 0 })
  }
  open(root, sorted)
  for (let frame = stack.at(-1); frame; frame = stack.at(-1)) {
    const entry = frame.entries[frame.at]
    if (!entry) {
      stack.pop()
      onPath.delete(frame.value)
      out.push(frame.isList ? ']' : ' }')
      continue
    }
    const [name, member] = entry
    out.push(frame.at++ ? ', ' : '')
    if (name !== undefined) {
      out.push(`${canonicalJson(name)}: `)
    }
    if (typeof member === 'object' && member !== null) {
      open(member, sortsBelow(frame.sorted, name))
    } else {
      out.push(canonicalJson(member))
    }
  }
  return out.join('')
}
