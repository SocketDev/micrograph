import {
  MICRO_SBOM_NAME,
  MICRO_SBOM_VERSION,
  isObject,
  isPosition,
  microSBOMListFlags,
} from './document.js'
import { refuseGraphText } from '../graph/graph-validate.js'
import { macrographDifference } from './macrograph.js'
import { MicroSBOMOverlays } from '../overlay/overlay.js'
import { GraphOverlayError } from '../overlay/overlay-forms.js'
import {
  graphScopedSpec,
  isGraphBodySpec,
  isGraphOverlayName,
} from '../overlay/overlay-registry.js'
import { GraphTreeMeter } from '../overlay/subject-index.js'
import { MicroSBOMRecordError, MicroSBOMStore } from '../store/store.js'

import type {
  MicroSBOMMacrograph,
  MicroSBOMMacrographDependency,
  MicroSBOMMacrographDependencyGroup,
  MicroSBOMMacrographDependencyValues,
  MicroSBOMMacrographMember,
  MicroSBOMMacrographOverlays,
  MicroSBOMMacrographPackageValues,
  MicroSBOMMacrographProducer,
  MicroSBOMMacrographReplacement,
  MicroSBOMMacrographWorkspace,
} from './macrograph.js'
import type { MicroSBOMListFlags } from './document.js'
import type { MicroSBOMLoadOptions } from '../overlay/overlay.js'
import type {
  GraphOverlayRegistry,
  MicroSBOMSubjectKind,
} from '../overlay/overlay-registry.js'
import type { MicroSBOMBatch } from '../store/store.js'

export type MicroSBOMMacrographRule =
  | 'encoding'
  | 'grammar'
  | 'unknownPackage'
  | 'notCanonical'

export class MicroSBOMMacrographError extends Error {
  constructor(
    readonly rule: MicroSBOMMacrographRule,
    message: string,
  ) {
    super(message)
  }
}

/** The overlays of a micrograph or a macrograph, whichever `text` is. */
export async function importMicroSBOM<P, Values>(
  text: string,
  idOf: (id: P) => string,
  registry: GraphOverlayRegistry<Values>,
  options: MicroSBOMLoadOptions = {},
): Promise<MicroSBOMOverlays<P, Values>> {
  const parsed: unknown = JSON.parse(text)
  if (Array.isArray(parsed)) {
    const doc: unknown[] = parsed
    return MicroSBOMOverlays.load(doc, idOf, registry, options)
  }
  if (!isObject(parsed) || parsed['encoding'] !== 'macrograph') {
    throw new MicroSBOMMacrographError(
      'encoding',
      'The text is neither a micrograph nor a macrograph',
    )
  }
  await refuseGraphText(parsed)
  const macrograph = new MacrographReader(registry).macrograph(parsed)
  const { store, values, nodeOf } = await graphOf(macrograph)
  const written = await store.numbering()
  const meter = options.meter ?? new GraphTreeMeter(options.treeBudget)
  const overlays = await MicroSBOMOverlays.load(
    await store.document(),
    idOf,
    registry,
    { meter },
  )
  const numbering = await overlays.store.documentNumbering()
  for (const { name, path, value } of values) {
    const nodes = path.map(ref => numbering.node(written.position(nodeOf(ref))))
    set(overlays, name, nodes, value)
  }
  const differs = await macrographDifference(overlays, macrograph, meter)
  if (differs !== undefined) {
    throw new MicroSBOMMacrographError(
      'notCanonical',
      `The macrograph is not the one its graph writes, at macrograph${differs}`,
    )
  }
  return overlays
}

type Fields = Record<string, unknown>

class MacrographReader<Values> {
  constructor(private readonly registry: GraphOverlayRegistry<Values>) {}

  macrograph(given: Fields): MicroSBOMMacrograph {
    if (given['spec'] !== MICRO_SBOM_NAME) {
      throw new MicroSBOMRecordError('W0', `W0: the macrograph is no ${MICRO_SBOM_NAME}`)
    }
    if (given['version'] !== MICRO_SBOM_VERSION) {
      throw new MicroSBOMRecordError(
        'E5',
        `E5: the macrograph is not of version ${MICRO_SBOM_VERSION}`,
      )
    }
    const producers = given['producers']
    if (!Array.isArray(producers)) {
      throw shape('.producers', 'is no list')
    }
    const listed: unknown[] = producers
    const packages = this.packageValues(given, '', 'package')
    return {
      spec: MICRO_SBOM_NAME,
      encoding: 'macrograph',
      version: MICRO_SBOM_VERSION,
      producers: listed.map((producer, index) =>
        this.producer(producer, `.producers[${index}]`),
      ),
      ...(packages ? { packages } : {}),
    }
  }

  private producer(value: unknown, at: string): MicroSBOMMacrographProducer {
    const given = fields(value, at)
    const source = optionalString(given, 'source', at)
    const overlays = this.overlays(given, at, 'producer')
    const packages = this.packageValues(given, at, 'producerPackage')
    return {
      tool: string(given, 'tool', at),
      ...(source === undefined ? {} : { source }),
      workspaces: required(given, 'workspaces', at, (workspace, place) =>
        this.workspace(workspace, place),
      ),
      ...(overlays ? { overlays } : {}),
      ...(packages ? { packages } : {}),
    }
  }

  private workspace(value: unknown, at: string): MicroSBOMMacrographWorkspace {
    const given = fields(value, at)
    const listed = given['dependencies']
    const index = indexIn(Array.isArray(listed) ? listed.length : 0)
    const dependencies = optional(given, 'dependencies', at, (entry, place) =>
      dependency(entry, place, index),
    )
    const unreached = optional(given, 'unreached', at, index)
    const overlays = this.overlays(given, at, 'workspace')
    return {
      root: string(given, 'root', at),
      members: required(given, 'members', at, (member, place) =>
        this.member(member, place, index),
      ),
      ...(dependencies ? { dependencies } : {}),
      ...(unreached ? { unreached } : {}),
      ...(overlays ? { overlays } : {}),
    }
  }

  private member(value: unknown, at: string, index: Index): MicroSBOMMacrographMember {
    const given = fields(value, at)
    const pkg = given['package']
    const groups = optional(given, 'dependencyGroups', at, (group, place) =>
      this.group(group, place, index),
    )
    const overlays = this.overlays(given, at, 'member')
    const dependencies = this.dependencyValues(
      given,
      'dependencies',
      at,
      'memberDependency',
      index,
    )
    return {
      key: string(given, 'key', at),
      ...(pkg === undefined ? {} : { package: packageOf(pkg, `${at}.package`) }),
      ...(groups ? { dependencyGroups: groups } : {}),
      ...(overlays ? { overlays } : {}),
      ...(dependencies ? { dependencies } : {}),
    }
  }

  private group(
    value: unknown,
    at: string,
    index: Index,
  ): MicroSBOMMacrographDependencyGroup {
    const given = fields(value, at)
    const direct = optional(given, 'direct', at, index)
    const replacements = optional(
      given,
      'replacements',
      at,
      (replacement, place): MicroSBOMMacrographReplacement => {
        const pair = fields(replacement, place)
        return {
          from: index(pair['from'], `${place}.from`),
          to: index(pair['to'], `${place}.to`),
        }
      },
    )
    const overlays = this.overlays(given, at, 'group')
    const uses = this.dependencyValues(given, 'uses', at, 'use', index)
    return {
      name: string(given, 'name', at),
      ...listFlags(given, at),
      ...(direct ? { direct } : {}),
      ...(replacements ? { replacements } : {}),
      ...(overlays ? { overlays } : {}),
      ...(uses ? { uses } : {}),
    }
  }

  private packageValues(
    given: Fields,
    at: string,
    kind: 'package' | 'producerPackage',
  ): MicroSBOMMacrographPackageValues[] | undefined {
    return this.valuesOf(given, 'packages', at, kind, (entry, place) => ({
      package: packageOf(entry['package'], `${place}.package`),
    }))
  }

  private dependencyValues(
    given: Fields,
    name: string,
    at: string,
    kind: 'use' | 'memberDependency',
    index: Index,
  ): MicroSBOMMacrographDependencyValues[] | undefined {
    return this.valuesOf(given, name, at, kind, (entry, place) => ({
      dependency: index(entry['dependency'], `${place}.dependency`),
    }))
  }

  private valuesOf<Subject>(
    given: Fields,
    name: string,
    at: string,
    kind: MicroSBOMSubjectKind,
    subject: (entry: Fields, at: string) => Subject,
  ): (Subject & { overlays: MicroSBOMMacrographOverlays })[] | undefined {
    const listed = optional(given, name, at, (value, place) => {
      const entry = fields(value, place)
      const read = subject(entry, place)
      if (entry['overlays'] === undefined) {
        throw shape(`${place}.overlays`, 'is missing')
      }
      const overlays = this.overlays(entry, place, kind)
      return overlays && { ...read, overlays }
    })
    const kept = listed?.filter(entry => entry !== undefined)
    return kept?.length ? kept : undefined
  }

  // Skips overlays the registry does not have or writers leave out, as a
  // micrograph's reader and writer do.
  private overlays(
    given: Fields,
    at: string,
    kind: MicroSBOMSubjectKind,
  ): MicroSBOMMacrographOverlays | undefined {
    const value = given['overlays']
    if (value === undefined) {
      return undefined
    }
    const named = Object.entries(fields(value, `${at}.overlays`))
    if (!named.length) {
      throw shape(`${at}.overlays`, 'is empty')
    }
    const kept: [string, unknown][] = []
    for (const [name, values] of named) {
      if (!isGraphOverlayName(this.registry, name)) {
        continue
      }
      const spec = this.registry[name]
      if (isGraphBodySpec(spec)) {
        throw new GraphOverlayError('O1', name, `holds bodies, but has a value at ${at}`)
      }
      if (spec.written === false) {
        continue
      }
      if (spec.subject !== kind) {
        throw new GraphOverlayError(
          'O1',
          name,
          `is of ${spec.subject} subjects, but has a value on a ${kind} at ${at}`,
        )
      }
      kept.push([name, values])
    }
    return kept.length ? Object.fromEntries(kept) : undefined
  }
}

function shape(at: string, detail: string): MicroSBOMMacrographError {
  return new MicroSBOMMacrographError('grammar', `Macrograph${at} ${detail}`)
}

function fields(value: unknown, at: string): Fields {
  if (!isObject(value)) {
    throw shape(at, 'is no object')
  }
  return value
}

function string(given: Fields, name: string, at: string): string {
  const value = optionalString(given, name, at)
  if (value === undefined) {
    throw shape(`${at}.${name}`, 'is missing')
  }
  return value
}

function optionalString(
  given: Fields,
  name: string,
  at: string,
): string | undefined {
  const value = given[name]
  if (value !== undefined && typeof value !== 'string') {
    throw shape(`${at}.${name}`, 'is no string')
  }
  return value
}

function packageOf(value: unknown, at: string): { id: string } {
  return { id: string(fields(value, at), 'id', at) }
}

function dependency(
  value: unknown,
  at: string,
  index: Index,
): MicroSBOMMacrographDependency {
  const given = fields(value, at)
  const member = optionalString(given, 'member', at)
  const pkg = given['package']
  const flags = listFlags(given, at)
  const dependsOn = optional(given, 'dependsOn', at, index)
  const rest = dependsOn ? { dependsOn } : {}
  if ((member === undefined) === (pkg === undefined)) {
    throw new MicroSBOMRecordError(
      'W2',
      `W2: macrograph${at} names ${member === undefined ? 'neither' : 'both'} a member and a package`,
    )
  }
  if (member === undefined) {
    return { package: packageOf(pkg, `${at}.package`), ...flags, ...rest }
  }
  if (flags.unresolved) {
    throw new MicroSBOMRecordError('W2', `W2: macrograph${at} is an unresolved module`)
  }
  return { member, ...rest }
}

function listFlags(given: Fields, at: string): MicroSBOMListFlags {
  const unresolved = flag(given, 'unresolved', at)
  const incomplete = flag(given, 'incomplete', at)
  if (incomplete && !unresolved) {
    throw new MicroSBOMRecordError(
      'W2',
      `W2: macrograph${at} is incomplete only when unresolved too`,
    )
  }
  return microSBOMListFlags({ unresolved, incomplete })
}

function flag(given: Fields, name: string, at: string): boolean {
  const value = given[name]
  if (value !== undefined && value !== true) {
    throw new MicroSBOMRecordError('W2', `W2: macrograph${at}.${name} is other than true`)
  }
  return value === true
}

type Index = (value: unknown, at: string) => number

function indexIn(size: number): Index {
  return (index, at) => {
    if (!isPosition(index)) {
      throw shape(at, 'is no index')
    }
    if (index >= size) {
      throw new MicroSBOMRecordError(
        'W1',
        `W1: macrograph${at} is ${index}, past the workspace's ${size} dependencies`,
      )
    }
    return index
  }
}

function optional<T>(
  given: Fields,
  name: string,
  at: string,
  read: (value: unknown, at: string) => T,
): T[] | undefined {
  const value = given[name]
  if (value === undefined) {
    return undefined
  }
  if (!Array.isArray(value)) {
    throw shape(`${at}.${name}`, 'is no list')
  }
  const listed: unknown[] = value
  if (!listed.length) {
    throw new MicroSBOMRecordError('W5', `W5: macrograph${at}.${name} is empty`)
  }
  return listed.map((element, index) => read(element, `${at}.${name}[${index}]`))
}

function required<T>(
  given: Fields,
  name: string,
  at: string,
  read: (value: unknown, at: string) => T,
): T[] {
  const listed = optional(given, name, at, read)
  if (!listed) {
    throw shape(`${at}.${name}`, 'is missing')
  }
  return listed
}

type Value = { name: string; path: readonly number[]; value: unknown }

async function graphOf(
  macrograph: MicroSBOMMacrograph,
): Promise<{
  store: MicroSBOMStore<string>
  values: Value[]
  nodeOf: (ref: number) => number
}> {
  const store = new MicroSBOMStore((id: string) => id)
  const batch = store.batch()
  const packages = new Map<string, number>()
  const pkg = (id: string) => {
    const found = packages.get(id)
    if (found !== undefined) {
      return found
    }
    const added = batch.add({ kind: 'package', id })
    packages.set(id, added)
    return added
  }
  const values: Value[] = []
  const valued = (
    path: readonly number[],
    overlays: MicroSBOMMacrographOverlays | undefined,
  ) => {
    for (const [name, value] of Object.entries(overlays ?? {})) {
      values.push({ name, path, value })
    }
  }
  const producers = macrograph.producers.map(producer => {
    const at = batch.reserve()
    const workspaces = producer.workspaces.map(workspace =>
      workspaceOf(batch, pkg, valued, at, workspace),
    )
    const { tool, source } = producer
    batch.define(at, {
      kind: 'producer',
      tool,
      ...(source === undefined ? {} : { source }),
      workspaces,
    })
    valued([at], producer.overlays)
    return at
  })
  for (const [index, producer] of macrograph.producers.entries()) {
    for (const entry of producer.packages ?? []) {
      valued([nth(producers, index), known(packages, entry.package.id)], entry.overlays)
    }
  }
  for (const entry of macrograph.packages ?? []) {
    valued([known(packages, entry.package.id)], entry.overlays)
  }
  return { store, values, nodeOf: await batch.commit() }
}

function known(packages: ReadonlyMap<string, number>, id: string): number {
  const found = packages.get(id)
  if (found === undefined) {
    throw new MicroSBOMMacrographError(
      'unknownPackage',
      `The macrograph has values of package ${id}, which it has not`,
    )
  }
  return found
}

function workspaceOf(
  batch: MicroSBOMBatch<string>,
  pkg: (id: string) => number,
  valued: (
    path: readonly number[],
    overlays: MicroSBOMMacrographOverlays | undefined,
  ) => void,
  producer: number,
  workspace: MicroSBOMMacrographWorkspace,
): number {
  const at = batch.reserve()
  const members = workspace.members.map(() => batch.reserve())
  const keys = new Map<string, number>()
  for (const [index, { key }] of workspace.members.entries()) {
    if (keys.has(key)) {
      throw new MicroSBOMRecordError('W3c', `W3c: a workspace has two members ${key}`)
    }
    keys.set(key, nth(members, index))
  }
  const keyed = (key: string, rule: 'W3' | 'W3b') => {
    const member = keys.get(key)
    if (member === undefined) {
      throw new MicroSBOMRecordError(rule, `${rule}: a workspace has no member ${key}`)
    }
    return member
  }
  const given = workspace.dependencies ?? []
  const dependencies = given.map(() => batch.reserve())
  const dependencyAt = (index: number) => nth(dependencies, index)
  for (const [index, written] of given.entries()) {
    const ref = dependencyAt(index)
    const dependsOn = written.dependsOn?.map(dependencyAt)
    const rest = dependsOn ? { dependsOn } : {}
    if ('member' in written) {
      batch.define(ref, {
        kind: 'dependency',
        member: keyed(written.member, 'W3b'),
        ...rest,
      })
    } else {
      batch.define(ref, {
        kind: 'dependency',
        package: pkg(written.package.id),
        ...microSBOMListFlags(written),
        ...rest,
      })
    }
  }
  const path = [producer, at]
  for (const [index, member] of workspace.members.entries()) {
    const ref = nth(members, index)
    const memberPath = [...path, ref]
    const groups = (member.dependencyGroups ?? []).map(group => {
      const direct = group.direct?.map(dependencyAt)
      const replacements = group.replacements?.map(({ from, to }) =>
        batch.add({
          kind: 'replacement',
          from: dependencyAt(from),
          to: dependencyAt(to),
        }),
      )
      const added = batch.add({
        kind: 'dependencyGroup',
        name: group.name,
        ...microSBOMListFlags(group),
        ...(direct ? { direct } : {}),
        ...(replacements ? { replacements } : {}),
      })
      valued([...memberPath, added], group.overlays)
      for (const use of group.uses ?? []) {
        valued([...memberPath, added, dependencyAt(use.dependency)], use.overlays)
      }
      return added
    })
    batch.define(ref, {
      kind: 'member',
      key: member.key,
      ...(member.package ? { package: pkg(member.package.id) } : {}),
      ...(groups.length ? { dependencyGroups: groups } : {}),
    })
    valued(memberPath, member.overlays)
    for (const entry of member.dependencies ?? []) {
      valued([...memberPath, dependencyAt(entry.dependency)], entry.overlays)
    }
  }
  const unreached = workspace.unreached?.map(dependencyAt)
  batch.define(at, {
    kind: 'workspace',
    root: keyed(workspace.root, 'W3'),
    members,
    ...(unreached ? { unreached } : {}),
  })
  valued(path, workspace.overlays)
  return at
}

function nth(refs: readonly number[], index: number): number {
  const ref = refs[index]
  if (ref === undefined) {
    throw new Error(`No ref ${index} of ${refs.length}`)
  }
  return ref
}

function set<P, Values>(
  overlays: MicroSBOMOverlays<P, Values>,
  name: string,
  path: readonly number[],
  value: unknown,
): void {
  if (!isGraphOverlayName(overlays.registry, name)) {
    throw new Error(`Overlay ${name} is not registered`)
  }
  const spec = graphScopedSpec(overlays.registry, name)
  const each: unknown[] = spec.repeatable && Array.isArray(value) ? value : [value]
  if (spec.repeatable && (!Array.isArray(value) || !each.length)) {
    throw new GraphOverlayError('O3', name, 'is repeatable, but a value is no list of values')
  }
  for (const one of each) {
    if (!spec.isValue(one)) {
      throw new GraphOverlayError('O3', name, 'has a value its spec refuses')
    }
    overlays.set(name, path, one)
  }
}
