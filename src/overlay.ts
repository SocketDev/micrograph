import { canonicalJson, compareCodeUnits } from './canonical-json.js'
import { classifyRichSBOMRecords } from './core-rules.js'
import { isObject, isPosition, richSBOMSlot } from './document.js'
import { FixedListIndex } from './int-list-index.js'
import { RankableEdges, rankInOrder } from './refine-in-order.js'
import {
  RichSBOMOverlayError,
  layOutRichSBOMOverlay,
  layOutRichSBOMOverlayTexts,
  readRichSBOMOverlayForm,
  richSBOMOverlayBodyText,
  richSBOMOverlayRecordText,
} from './overlay-forms.js'
import {
  defineRichSBOMRegistry,
  isRichSBOMBodySpec,
  isRichSBOMOverlayName,
  richSBOMOverlayNames,
  richSBOMReferencedSpec,
  richSBOMScopedSpec,
} from './overlay-registry.js'
import {
  RichSBOMRecordError,
  RichSBOMStore,
  richSBOMChunks,
  richSBOMNodeOf,
} from './store.js'
import { shouldYieldEventLoop, yieldEventLoop } from './yield.js'

import type {
  RichSBOM,
  RichSBOMKind,
  RichSBOMOverlayBody,
  RichSBOMOverlayRecord,
} from './document.js'
import type { RichSBOMOverlayRule } from './overlay-forms.js'
import type {
  RichSBOMBodySpec,
  RichSBOMOverlayName,
  RichSBOMOverlaySpec,
  RichSBOMRegistry,
  RichSBOMSubjectKind,
} from './overlay-registry.js'
import type { RichSBOMNodeInput, RichSBOMNumbering } from './store.js'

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

export function documentSubjectGraph(
  doc: readonly unknown[],
  nodes: readonly (RichSBOMNodeInput<string> | undefined)[] = doc.map(
    (record, at) => richSBOMNodeOf(record, at),
  ),
): RichSBOMSubjectGraph {
  const at = <Kind extends RichSBOMKind>(
    position: number,
    kind: Kind,
  ): Extract<RichSBOMNodeInput<string>, { kind: Kind }> => {
    const node = nodes[position]
    if (!node || !isNodeOf(node, kind)) {
      throw new Error(`The document has no ${kind} at ${position}`)
    }
    return node
  }
  const positions = (kind: RichSBOMKind) =>
    nodes.flatMap((node, position) => (node?.kind === kind ? [position] : []))
  const replacements = new Map<number, ReadonlyMap<number, number>>()
  return {
    size: doc.length,
    producers: positions('producer'),
    packages: positions('package'),
    workspaces: producer => at(producer, 'producer').workspaces,
    members: workspace => at(workspace, 'workspace').members,
    unreached: workspace => at(workspace, 'workspace').unreached ?? [],
    memberPackage: member => at(member, 'member').package,
    groups: member => at(member, 'member').dependencyGroups ?? [],
    direct: group => at(group, 'dependencyGroup').direct ?? [],
    replacements: group => {
      let found = replacements.get(group)
      if (!found) {
        found = new Map(
          (at(group, 'dependencyGroup').replacements ?? []).map(replacement => {
            const { from, to } = at(replacement, 'replacement')
            return [from, to]
          }),
        )
        replacements.set(group, found)
      }
      return found
    },
    dependsOn: dependency => at(dependency, 'dependency').dependsOn ?? [],
    dependencyPackage: dependency => {
      const node = at(dependency, 'dependency')
      return 'package' in node ? node.package : undefined
    },
  }
}

const PRODUCER_WORKSPACES = richSBOMSlot('producer', 'workspaces')
const WORKSPACE_ROOT = richSBOMSlot('workspace', 'root')
const WORKSPACE_MEMBERS = richSBOMSlot('workspace', 'members')
const WORKSPACE_UNREACHED = richSBOMSlot('workspace', 'unreached')
const MEMBER_PACKAGE = richSBOMSlot('member', 'package')
const MEMBER_GROUPS = richSBOMSlot('member', 'dependencyGroups')
const GROUP_DIRECT = richSBOMSlot('dependencyGroup', 'direct')
const GROUP_REPLACEMENTS = richSBOMSlot('dependencyGroup', 'replacements')
// Both dependency forms keep their subject in this slot.
const DEPENDENCY_SUBJECT = richSBOMSlot('dependency', 'package')
const DEPENDENCY_DEPENDS_ON = richSBOMSlot('dependency', 'dependsOn')
const REPLACEMENT_FROM = richSBOMSlot('replacement', 'from')
const REPLACEMENT_TO = richSBOMSlot('replacement', 'to')

/** Numbered as `chunks` would write it, without writing it. */
export function storeSubjectGraph<P>(
  store: RichSBOMStore<P>,
  numbering: RichSBOMNumbering,
): RichSBOMSubjectGraph {
  const node = (kind: RichSBOMKind, position: number) => {
    const found = numbering.nodeAt(position)
    if (found === undefined || store.kindOf(found) !== kind) {
      throw new Error(`The store numbers no ${kind} at ${position}`)
    }
    return found
  }
  const ordered = (targets: Int32Array) =>
    Array.from(targets, target => numbering.position(target))
  const set = (targets: Int32Array) => ordered(targets).sort((x, y) => x - y)
  const one = (of: number, slot: number) => {
    const [target] = store.targetsOf(of, slot)
    if (target === undefined) {
      throw new Error(`Node ${of} has no edge in slot ${slot}`)
    }
    return target
  }
  const dependsOn = new Map<number, number[]>()
  const replacements = new Map<number, ReadonlyMap<number, number>>()
  return {
    size: numbering.end,
    producers: numbering.table('producer').map(producer =>
      numbering.position(producer),
    ),
    packages: numbering.table('package').map(pkg => numbering.position(pkg)),
    workspaces: producer =>
      set(store.targetsOf(node('producer', producer), PRODUCER_WORKSPACES)),
    members: workspace =>
      ordered(store.targetsOf(node('workspace', workspace), WORKSPACE_MEMBERS)),
    unreached: workspace =>
      set(store.targetsOf(node('workspace', workspace), WORKSPACE_UNREACHED)),
    memberPackage: member => {
      const [pkg] = store.targetsOf(node('member', member), MEMBER_PACKAGE)
      return pkg === undefined ? undefined : numbering.position(pkg)
    },
    groups: member =>
      ordered(store.targetsOf(node('member', member), MEMBER_GROUPS)),
    direct: group =>
      ordered(store.targetsOf(node('dependencyGroup', group), GROUP_DIRECT)),
    replacements: group => {
      let found = replacements.get(group)
      if (!found) {
        found = new Map(
          Array.from(
            store.targetsOf(node('dependencyGroup', group), GROUP_REPLACEMENTS),
            replacement => [
              numbering.position(one(replacement, REPLACEMENT_FROM)),
              numbering.position(one(replacement, REPLACEMENT_TO)),
            ],
          ),
        )
        replacements.set(group, found)
      }
      return found
    },
    dependsOn: dependency => {
      let found = dependsOn.get(dependency)
      if (!found) {
        found = set(
          store.targetsOf(
            node('dependency', dependency),
            DEPENDENCY_DEPENDS_ON,
          ),
        )
        dependsOn.set(dependency, found)
      }
      return found
    },
    dependencyPackage: dependency => {
      const subject = one(node('dependency', dependency), DEPENDENCY_SUBJECT)
      return store.kindOf(subject) === 'package'
        ? numbering.position(subject)
        : undefined
    },
  }
}

/** `path` is reused: it is valid during its visit only. */
export async function forEachRichSBOMSubject(
  graph: RichSBOMSubjectGraph,
  kind: RichSBOMSubjectKind,
  visit: (path: readonly number[]) => void,
): Promise<number> {
  let count = 0
  const path: number[] = []
  const emit = () => {
    count++
    visit(path)
  }
  const seen = new Uint32Array(graph.size)
  const listed = new Uint32Array(graph.size)
  let turn = 0
  let listing = 0
  const NONE: ReadonlyMap<number, number> = new Map()
  const walk = async (
    roots: ArrayLike<number>,
    replaced: ReadonlyMap<number, number>,
    visitUse: (dependency: number) => void,
  ) => {
    const mark = ++turn
    const stack: { children: ArrayLike<number>; next: number }[] = []
    const reach = (dependency: number) => {
      if (seen[dependency] === mark) {
        return
      }
      seen[dependency] = mark
      visitUse(dependency)
      stack.push({ children: graph.dependsOn(dependency), next: 0 })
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
  }
  const uses = (group: number, visitUse: (dependency: number) => void) =>
    walk(graph.direct(group), graph.replacements(group), visitUse)
  const members = async (
    inMember: (member: number) => Promise<void>,
  ): Promise<void> => {
    for (const producer of graph.producers) {
      path[0] = producer
      for (const workspace of Array.from(graph.workspaces(producer))) {
        path[1] = workspace
        for (const member of Array.from(graph.members(workspace))) {
          if (shouldYieldEventLoop()) {
            await yieldEventLoop()
          }
          path[2] = member
          await inMember(member)
        }
      }
    }
  }
  switch (kind) {
    case 'producer':
      for (const producer of graph.producers) {
        path[0] = producer
        emit()
      }
      break
    case 'workspace':
      for (const producer of graph.producers) {
        path[0] = producer
        for (const workspace of Array.from(graph.workspaces(producer))) {
          path[1] = workspace
          emit()
        }
      }
      break
    case 'member':
      await members(async () => emit())
      break
    case 'group':
      await members(async member => {
        for (const group of Array.from(graph.groups(member))) {
          path[3] = group
          emit()
        }
      })
      break
    case 'use':
      await members(async member => {
        for (const group of Array.from(graph.groups(member))) {
          path[3] = group
          await uses(group, dependency => {
            path[4] = dependency
            emit()
          })
        }
      })
      break
    case 'memberDependency':
      await members(async member => {
        const mark = ++listing
        const list = (dependency: number) => {
          if (listed[dependency] !== mark) {
            listed[dependency] = mark
            path[3] = dependency
            emit()
          }
        }
        for (const group of Array.from(graph.groups(member))) {
          await uses(group, list)
        }
        await walk(graph.unreached(path[1] ?? -1), NONE, list)
      })
      break
    case 'package':
      for (const pkg of graph.packages) {
        path[0] = pkg
        emit()
      }
      break
    case 'producerPackage':
      for (const producer of graph.producers) {
        path[0] = producer
        for (const pkg of await producerPackages(graph, producer)) {
          path[1] = pkg
          emit()
        }
      }
      break
  }
  path.length = RICH_SBOM_SUBJECT_PATHS[kind].length
  return count
}

async function producerPackages(
  graph: RichSBOMSubjectGraph,
  producer: number,
): Promise<number[]> {
  const packages = new Set<number>()
  const reached = new Uint8Array(graph.size)
  const pending: number[] = []
  const reach = (dependencies: ArrayLike<number>) => {
    for (const dependency of Array.from(dependencies)) {
      if (!reached[dependency]) {
        reached[dependency] = 1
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
}

export { RichSBOMOverlayError, type RichSBOMOverlayRule } from './overlay-forms.js'

export type RichSBOMBodies = ReadonlyMap<
  number,
  { readonly name: string; readonly value: unknown }
>

export function richSBOMOverlayRecords(doc: readonly unknown[]): {
  scoped: Map<string, Record<string, unknown>[]>
  bodies: RichSBOMBodies
} {
  const scoped = new Map<string, Record<string, unknown>[]>()
  const bodies = new Map<number, { name: string; value: unknown }>()
  const { classes, outOfBlock } = classifyRichSBOMRecords(doc)
  const late = new Set(outOfBlock.map(({ at }) => at))
  for (const [at, record] of doc.entries()) {
    const kind = classes[at]
    if ((kind !== 'body' && kind !== 'scoped') || !isObject(record)) {
      continue
    }
    const name = record['name']
    if (typeof name !== 'string') {
      throw new RichSBOMOverlayError('O1', '', `record ${at} has no name`)
    }
    if (kind === 'scoped') {
      const records = scoped.get(name)
      if (records) {
        records.push(record)
      } else {
        scoped.set(name, [record])
      }
    } else if (late.has(at)) {
      throw new RichSBOMRecordError(
        'W11',
        `W11: record ${at}, a body, follows a scoped overlay`,
      )
    } else if ('subjects' in record) {
      throw new RichSBOMOverlayError(
        'O2',
        name,
        `record ${at} has a subject count but no scope`,
      )
    } else {
      bodies.set(at, { name, value: record['value'] })
    }
  }
  return { scoped, bodies }
}

export type RichSBOMRegisteredOverlay<Name extends string = string> = {
  readonly name: Name
  readonly records: readonly Record<string, unknown>[]
  readonly spec: RichSBOMOverlaySpec<unknown>
  readonly bodySpec: RichSBOMBodySpec<unknown> | undefined
}

type Registered<Values> = RichSBOMRegisteredOverlay<RichSBOMOverlayName<Values>>

/** Records of a body's name are O1. */
export function registeredRichSBOMOverlays<Values>(
  registry: RichSBOMRegistry<Values>,
  scoped: ReadonlyMap<string, readonly Record<string, unknown>[]>,
): (Registered<Values> | RichSBOMOverlayError)[] {
  const found: (Registered<Values> | RichSBOMOverlayError)[] = []
  for (const [name, records] of scoped) {
    if (!isRichSBOMOverlayName(registry, name)) {
      continue
    }
    const spec = registry[name]
    if (isRichSBOMBodySpec(spec)) {
      found.push(
        new RichSBOMOverlayError('O1', name, 'holds bodies, but has a scope'),
      )
      continue
    }
    const { references } = spec
    found.push({
      name,
      records,
      spec,
      bodySpec:
        references === undefined
          ? undefined
          : richSBOMReferencedSpec(registry, name, references),
    })
  }
  return found
}

export function richSBOMOverlayValueCheck(
  { name, spec, bodySpec }: Omit<RichSBOMRegisteredOverlay, 'records'>,
  bodies: RichSBOMBodies,
): (raw: unknown) => unknown[] | RichSBOMOverlayError {
  const { references, repeatable } = spec
  const refused = (rule: RichSBOMOverlayRule, detail: string) =>
    new RichSBOMOverlayError(rule, name, detail)
  const written = references === undefined ? spec.isValue : isPosition
  const bodyTaken = new Map<number, boolean>()
  return raw => {
    let elements: unknown[]
    if (!repeatable) {
      elements = [raw]
    } else if (Array.isArray(raw) && raw.length > 0) {
      const listed: unknown[] = raw
      elements = listed
    } else {
      return refused('O3', 'holds no list of values')
    }
    if (!elements.every(written)) {
      return refused('O3', 'holds a value its spec refuses')
    }
    if (repeatable) {
      let last: string | undefined
      for (const element of elements) {
        const text = canonicalJson(element)
        if (last !== undefined && compareCodeUnits(last, text) >= 0) {
          return refused('O3', 'holds values out of order or repeated')
        }
        last = text
      }
    }
    if (references === undefined) {
      return elements
    }
    const values: unknown[] = []
    for (const position of elements) {
      const body = isPosition(position) ? bodies.get(position) : undefined
      if (!isPosition(position) || body?.name !== references) {
        return refused(
          'O4',
          `names ${canonicalJson(position)}, no body of ${references}`,
        )
      }
      let taken = bodyTaken.get(position)
      if (taken === undefined) {
        taken =
          spec.isValue(body.value) && (bodySpec?.isValue(body.value) ?? true)
        bodyTaken.set(position, taken)
      }
      if (!taken) {
        return refused('O3', 'references a body its spec refuses')
      }
      values.push(body.value)
    }
    return values
  }
}

// Walks give paths in order, so each prefix key is kept until its positions
// change.
class PrefixKeys {
  private readonly parts: number[] = []
  private readonly keys: string[] = ['']

  of(path: readonly number[], depth: number): readonly string[] {
    let kept = 0
    while (
      kept < depth &&
      kept < this.parts.length &&
      this.parts[kept] === path[kept]
    ) {
      kept++
    }
    this.parts.length = kept
    this.keys.length = kept + 1
    for (let length = kept + 1; length <= depth; length++) {
      const position = path[length - 1] ?? -1
      this.parts.push(position)
      const above = this.keys[length - 1]
      this.keys.push(length > 1 ? `${above},${position}` : `${position}`)
    }
    return this.keys
  }
}

type Scope = {
  subjects: number
  valueAt: (position: number) => unknown
  count: number
  reached: boolean
}

type OverlayValues = { path: number[]; value: unknown }[]

type Walked = {
  scopes: Map<string, Scope>
  deepest: number
  found: OverlayValues
}

// One walk per subject kind serves every overlay; one whose records do not
// fit the walk gives its error in place of values.
export async function richSBOMOverlayValues(
  graph: RichSBOMSubjectGraph,
  overlays: readonly Omit<RichSBOMRegisteredOverlay, 'bodySpec'>[],
): Promise<(OverlayValues | RichSBOMOverlayError)[]> {
  const walks: (Walked | RichSBOMOverlayError)[] = []
  const bySubject = new Map<RichSBOMSubjectKind, Walked[]>()
  for (const { name, records, spec } of overlays) {
    const scopes = await scopesOf(name, spec.subject, records)
    if (scopes instanceof RichSBOMOverlayError) {
      walks.push(scopes)
      continue
    }
    let deepest = 0
    for (const key of scopes.keys()) {
      deepest = Math.max(deepest, key === '' ? 0 : key.split(',').length)
    }
    const walk = { scopes, deepest, found: [] }
    walks.push(walk)
    const ofSubject = bySubject.get(spec.subject)
    if (ofSubject) {
      ofSubject.push(walk)
    } else {
      bySubject.set(spec.subject, [walk])
    }
  }
  for (const [subject, ofSubject] of bySubject) {
    const keys = new PrefixKeys()
    const deepest = Math.max(...ofSubject.map(walk => walk.deepest))
    await forEachRichSBOMSubject(graph, subject, path => {
      const prefixes = keys.of(path, Math.min(deepest, path.length))
      for (const walk of ofSubject) {
        const depth = Math.min(walk.deepest, path.length)
        for (let length = 0; length <= depth; length++) {
          const scope = walk.scopes.get(prefixes[length] ?? '')
          if (scope) {
            scope.reached = true
            const value = scope.valueAt(scope.count++)
            if (value !== undefined) {
              walk.found.push({ path: [...path], value })
            }
            break
          }
        }
      }
    })
  }
  return walks.map((walk, at) => {
    if (walk instanceof RichSBOMOverlayError) {
      return walk
    }
    const name = overlays[at]?.name ?? ''
    for (const [key, { reached, count, subjects }] of walk.scopes) {
      if (!reached) {
        return new RichSBOMOverlayError(
          'O1',
          name,
          `has scope [${key}], over no subject of its kind`,
        )
      }
      if (count !== subjects) {
        return new RichSBOMOverlayError(
          'O2',
          name,
          `has ${subjects} subjects where scope [${key}] has ${count}`,
        )
      }
    }
    return walk.found
  })
}

async function scopesOf(
  name: string,
  subject: RichSBOMSubjectKind,
  records: readonly Record<string, unknown>[],
): Promise<Map<string, Scope> | RichSBOMOverlayError> {
  const depth = RICH_SBOM_SUBJECT_PATHS[subject].length
  const scopes = new Map<string, Scope>()
  for (const record of records) {
    const { scope, subjects } = record
    if (
      !Array.isArray(scope) ||
      scope.length > depth ||
      !scope.every(isPosition)
    ) {
      return new RichSBOMOverlayError('O1', name, 'has no scope')
    }
    const positions: number[] = scope
    const key = positions.join(',')
    if (scopes.has(key)) {
      return new RichSBOMOverlayError(
        'O1',
        name,
        `has two records of scope [${key}]`,
      )
    }
    if (!isPosition(subjects)) {
      return new RichSBOMOverlayError('O2', name, 'has no subject count')
    }
    try {
      const valueAt = await readRichSBOMOverlayForm(name, record, subjects)
      scopes.set(key, { subjects, valueAt, count: 0, reached: false })
    } catch (error) {
      if (error instanceof RichSBOMOverlayError) {
        return error
      }
      throw error
    }
  }
  for (const key of scopes.keys()) {
    const positions = key === '' ? [] : key.split(',')
    for (let length = 0; length < positions.length; length++) {
      if (scopes.has(positions.slice(0, length).join(','))) {
        return new RichSBOMOverlayError(
          'O1',
          name,
          `has records of scope [${key}] and of a scope over it`,
        )
      }
    }
  }
  return scopes
}

// A subject's one value, or its first; `more` holds every value of a
// repeatable subject that has several.
type HeldValues = {
  readonly paths: FixedListIndex
  readonly texts: string[]
  readonly values: unknown[]
  readonly more: Map<number, Map<string, unknown>>
}

function heldText(held: HeldValues, id: number): string {
  const text = held.texts[id]
  if (text === undefined) {
    throw new Error(`No value held for subject ${id}`)
  }
  return text
}

function heldEntries(
  held: HeldValues,
  id: number,
): Iterable<[string, unknown]> {
  return held.more.get(id) ?? [[heldText(held, id), held.values[id]]]
}

type ScopeIndex = { scopes: FixedListIndex; ids: number[][] }

type Body = { name: string; text: string; value: unknown }

type Layout = {
  name: string
  scope: number[]
  texts: (string | undefined)[]
  valueOf: Map<string, unknown>
}

export class RichSBOMOverlays<P, Values> {
  private readonly values = new Map<RichSBOMOverlayName<Values>, HeldValues>()
  private readonly scopeIndex = new Map<
    RichSBOMOverlayName<Values>,
    ScopeIndex
  >()
  // Bumped by every value added, so an index built across yields is not
  // kept once a value it missed arrives.
  private generation = 0
  // One string per body text, so subjects sharing a body compare by identity
  // rather than by every character.
  private readonly bodyTexts = new Map<string, string>()

  constructor(
    readonly store: RichSBOMStore<P>,
    readonly registry: RichSBOMRegistry<Values>,
  ) {
    defineRichSBOMRegistry(registry)
  }

  /**
   * Skips records of names `registry` lacks, and throws for the first record
   * §8's checks refuse.
   */
  static async load<P, Values>(
    doc: readonly unknown[],
    idOf: (id: P) => string,
    registry: RichSBOMRegistry<Values>,
  ): Promise<RichSBOMOverlays<P, Values>> {
    const { store, numbering } = await RichSBOMStore.load(doc, idOf)
    const overlays = new RichSBOMOverlays(store, registry)
    const { scoped, bodies } = richSBOMOverlayRecords(doc)
    const registered = registeredRichSBOMOverlays(registry, scoped)
    const known = registered.flatMap(overlay =>
      overlay instanceof RichSBOMOverlayError ? [] : [overlay],
    )
    const walked = await richSBOMOverlayValues(
      storeSubjectGraph(store, numbering),
      known,
    )
    const nodeAt = (position: number) => {
      const node = numbering.nodeAt(position)
      if (node === undefined) {
        throw new Error(`No node at ${position}`)
      }
      return node
    }
    // Subjects referencing one body share its value, so its text too.
    const textOfBody = new Map<unknown, string>()
    for (const overlay of registered) {
      if (overlay instanceof RichSBOMOverlayError) {
        throw overlay
      }
      const values = walked[known.indexOf(overlay)]
      if (!values || values instanceof RichSBOMOverlayError) {
        throw values ?? new Error(`Overlay ${overlay.name} was not walked`)
      }
      const check = richSBOMOverlayValueCheck(overlay, bodies)
      const textOf = (element: unknown) => {
        if (overlay.spec.references === undefined) {
          return canonicalJson(element)
        }
        let text = textOfBody.get(element)
        if (text === undefined) {
          text = canonicalJson(element)
          textOfBody.set(element, text)
        }
        return text
      }
      for (const { path, value } of values) {
        const checked = check(value)
        if (checked instanceof RichSBOMOverlayError) {
          throw checked
        }
        const nodes = path.map(nodeAt)
        for (const element of checked) {
          overlays.add(overlay.name, nodes, element, textOf(element), true)
        }
      }
    }
    return overlays
  }

  get names(): RichSBOMOverlayName<Values>[] {
    return richSBOMOverlayNames(this.registry).filter(
      name => this.size(name) > 0,
    )
  }

  size(name: RichSBOMOverlayName<Values>): number {
    return this.values.get(name)?.paths.size ?? 0
  }

  /** Keeps `value` itself, so the host must not change it afterwards. */
  set<Name extends RichSBOMOverlayName<Values>>(
    name: Name,
    path: readonly number[],
    value: Values[Name],
  ): void {
    this.state(name, path, value)
  }

  get<Name extends RichSBOMOverlayName<Values>>(
    name: Name,
    path: readonly number[],
  ): Values[Name] | undefined {
    return this.oneAt(name, this.values.get(name)?.paths.find(path) ?? -1)
  }

  all<Name extends RichSBOMOverlayName<Values>>(
    name: Name,
    path: readonly number[],
  ): Values[Name][] {
    return this.allAt(name, this.values.get(name)?.paths.find(path) ?? -1)
  }

  private oneAt<Name extends RichSBOMOverlayName<Values>>(
    name: Name,
    id: number,
  ): Values[Name] | undefined {
    const spec = this.registry[name]
    const held = this.values.get(name)
    if (isRichSBOMBodySpec(spec) || spec.repeatable || !held || id < 0) {
      return undefined
    }
    const value = held.values[id]
    if (!spec.isValue(value)) {
      throw new Error(`Overlay ${name} holds a value its spec refuses`)
    }
    return value
  }

  private allAt<Name extends RichSBOMOverlayName<Values>>(
    name: Name,
    id: number,
  ): Values[Name][] {
    const spec = this.registry[name]
    const held = this.values.get(name)
    if (!held || id < 0 || isRichSBOMBodySpec(spec) || !spec.repeatable) {
      return []
    }
    return [...heldEntries(held, id)]
      .sort(([x], [y]) => compareCodeUnits(x, y))
      .map(([, value]) => {
        if (!spec.isValue(value)) {
          throw new Error(`Overlay ${name} holds a value its spec refuses`)
        }
        return value
      })
  }

  async under<Name extends RichSBOMOverlayName<Values>>(
    name: Name,
    prefix: readonly number[],
  ): Promise<Map<number, Values[Name][]>> {
    const held = this.values.get(name)
    const found = new Map<number, Values[Name][]>()
    if (!held) {
      return found
    }
    let index = this.scopeIndex.get(name)
    if (!index) {
      const generation = this.generation
      const scopeWidth = held.paths.width - 1
      index = { scopes: new FixedListIndex(scopeWidth), ids: [] }
      for (let id = 0; id < held.paths.size; id++) {
        if (shouldYieldEventLoop()) {
          await yieldEventLoop()
        }
        const at = index.scopes.intern(
          held.paths.view(id).subarray(0, scopeWidth),
        )
        if (at === index.ids.length) {
          index.ids.push([id])
        } else {
          index.ids[at]?.push(id)
        }
      }
      if (generation === this.generation) {
        this.scopeIndex.set(name, index)
      }
    }
    const spec = this.registry[name]
    const repeatable = !isRichSBOMBodySpec(spec) && spec.repeatable
    const width = held.paths.width
    for (const id of index.ids[index.scopes.find(prefix)] ?? []) {
      const last = held.paths.at(id, width - 1)
      if (repeatable) {
        found.set(last, this.allAt(name, id))
      } else {
        const value = this.oneAt(name, id)
        found.set(last, value === undefined ? [] : [value])
      }
    }
    return found
  }

  *subjects(name: RichSBOMOverlayName<Values>): Generator<number[]> {
    const held = this.values.get(name)
    for (let id = 0; held && id < held.paths.size; id++) {
      yield held.paths.list(id)
    }
  }

  copyTo<Q>(
    target: RichSBOMOverlays<Q, Values>,
    nodeOf: (node: number) => number,
  ): void {
    const checked = target.registry === this.registry
    for (const [name, held] of this.values) {
      const { references } = richSBOMScopedSpec(this.registry, name)
      // Equal texts of separate copies compare in full, so each is held once.
      const targetTexts = new Map<string, string>()
      const textIn = (text: string) => {
        let found = targetTexts.get(text)
        if (found === undefined) {
          found = target.heldText(references, text)
          targetTexts.set(text, found)
        }
        return found
      }
      for (let id = 0; id < held.paths.size; id++) {
        const path = held.paths.list(id).map(nodeOf)
        for (const [text, value] of heldEntries(held, id)) {
          const written = references === undefined ? text : textIn(text)
          target.add(name, path, value, written, checked)
        }
      }
    }
  }

  /** Bodies first, so every reference to one points back (W10). */
  async encode(): Promise<(RichSBOMOverlayBody | RichSBOMOverlayRecord)[]> {
    const { bodies, scoped } = await this.laidOut()
    const records: (RichSBOMOverlayBody | RichSBOMOverlayRecord)[] = []
    for (const { name, value } of bodies) {
      records.push({ type: 'overlay', name, value })
    }
    for (const { name, scope, texts, valueOf } of scoped) {
      const form = await layOutRichSBOMOverlay(texts, valueOf)
      if (form) {
        records.push({
          type: 'overlay',
          name,
          scope,
          subjects: texts.length,
          ...form,
        })
      }
    }
    return records
  }

  private async laidOut(): Promise<{ bodies: Body[]; scoped: Layout[] }> {
    const numbering = await this.store.numbering()
    const graph = storeSubjectGraph(this.store, numbering)
    const { bodies, positionOf } = this.bodies(numbering.end)
    type Encoding = {
      name: RichSBOMOverlayName<Values>
      spec: RichSBOMOverlaySpec<unknown>
      held: HeldValues | undefined
      scopes: Map<string, Layout>
      matched: number
    }
    const encodings: Encoding[] = []
    const bySubject = new Map<RichSBOMSubjectKind, Encoding[]>()
    for (const name of this.names) {
      const spec = richSBOMScopedSpec(this.registry, name)
      const encoding = {
        name,
        spec,
        held: this.values.get(name),
        scopes: new Map(),
        matched: 0,
      }
      encodings.push(encoding)
      const ofSubject = bySubject.get(spec.subject)
      if (ofSubject) {
        ofSubject.push(encoding)
      } else {
        bySubject.set(spec.subject, [encoding])
      }
    }
    const nodeAt = (position: number) => {
      const found = numbering.nodeAt(position)
      if (found === undefined) {
        throw new Error(`No node at ${position}`)
      }
      return found
    }
    for (const [subject, ofSubject] of bySubject) {
      const scopeKeys = new PrefixKeys()
      const nodes: number[] = []
      await forEachRichSBOMSubject(graph, subject, path => {
        const scopeKey = scopeKeys.of(path, path.length - 1)[path.length - 1]
        nodes.length = path.length
        for (let at = 0; at < path.length; at++) {
          nodes[at] = nodeAt(path[at] ?? -1)
        }
        for (const encoding of ofSubject) {
          let laidOut = encoding.scopes.get(scopeKey ?? '')
          if (!laidOut) {
            laidOut = {
              name: encoding.name,
              scope: path.slice(0, -1),
              texts: [],
              valueOf: new Map(),
            }
            encoding.scopes.set(scopeKey ?? '', laidOut)
          }
          const id = encoding.held?.paths.find(nodes) ?? -1
          if (!encoding.held || id < 0) {
            laidOut.texts.push(undefined)
            continue
          }
          encoding.matched++
          const { text, value } = this.written(
            encoding,
            encoding.held,
            id,
            positionOf,
          )
          laidOut.valueOf.set(text, value)
          laidOut.texts.push(text)
        }
      })
    }
    const scoped: Layout[] = []
    for (const { name, spec, scopes, matched } of encodings) {
      if (matched !== this.size(name)) {
        throw new Error(
          `Overlay ${name} has ${this.size(name) - matched} values for subjects the document has no ${spec.subject} for`,
        )
      }
      scoped.push(...scopes.values())
    }
    return { bodies, scoped }
  }

  private written(
    { name, spec }: { name: string; spec: RichSBOMOverlaySpec<unknown> },
    held: HeldValues,
    id: number,
    positionOf: ReadonlyMap<string, ReadonlyMap<string, number>>,
  ): { text: string; value: unknown } {
    const { references } = spec
    const one = (text: string, value: unknown) => {
      if (references === undefined) {
        return { text, value }
      }
      const position = positionOf.get(references)?.get(text)
      if (position === undefined) {
        throw new Error(`Overlay ${name} has a value of no body`)
      }
      return { text: canonicalJson(position), value: position }
    }
    if (!spec.repeatable) {
      return one(heldText(held, id), held.values[id])
    }
    const sorted = [...heldEntries(held, id)]
      .map(([text, value]) => one(text, value))
      .sort((x, y) => compareCodeUnits(x.text, y.text))
    return {
      text: `[${sorted.map(({ text }) => text).join(',')}]`,
      value: sorted.map(({ value }) => value),
    }
  }

  private bodies(start: number): {
    bodies: Body[]
    positionOf: Map<string, Map<string, number>>
  } {
    const byName = new Map<string, Map<string, unknown>>()
    for (const name of this.names) {
      const { references } = richSBOMScopedSpec(this.registry, name)
      if (references === undefined) {
        continue
      }
      const texts = byName.get(references) ?? new Map<string, unknown>()
      byName.set(references, texts)
      const held = this.values.get(name)
      for (let id = 0; held && id < held.paths.size; id++) {
        for (const [text, value] of heldEntries(held, id)) {
          texts.set(text, value)
        }
      }
    }
    const bodies: Body[] = []
    const positionOf = new Map<string, Map<string, number>>()
    for (const name of [...byName.keys()].sort(compareCodeUnits)) {
      const texts = byName.get(name) ?? new Map<string, unknown>()
      const positions = new Map<string, number>()
      positionOf.set(name, positions)
      for (const text of [...texts.keys()].sort(compareCodeUnits)) {
        positions.set(text, start + bodies.length)
        bodies.push({ name, text, value: texts.get(text) })
      }
    }
    return { bodies, positionOf }
  }

  // Each text is its value's canonical JSON as it was set, so records are
  // written from the texts.
  async *records(): AsyncGenerator<string> {
    yield* this.store.records()
    const { bodies, scoped } = await this.laidOut()
    for (const { name, text } of bodies) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      yield richSBOMOverlayBodyText(name, text)
    }
    for (let layout = scoped.shift(); layout; layout = scoped.shift()) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const { name, scope, texts, valueOf } = layout
      const form = await layOutRichSBOMOverlayTexts(texts, valueOf.keys())
      if (form) {
        yield richSBOMOverlayRecordText(name, scope, texts.length, form)
      }
    }
  }

  chunks(size = 1 << 16): AsyncGenerator<string> {
    return richSBOMChunks(this.records(), size)
  }

  async document(): Promise<RichSBOM> {
    const doc: RichSBOM = []
    for await (const text of this.records()) {
      doc.push(JSON.parse(text))
    }
    return doc
  }

  private heldText(references: string | undefined, text: string): string {
    if (references === undefined) {
      return text
    }
    const found = this.bodyTexts.get(text)
    if (found !== undefined) {
      return found
    }
    this.bodyTexts.set(text, text)
    return text
  }

  /** Like `set`, for a value of unknown type, which its spec checks. */
  state(
    name: RichSBOMOverlayName<Values>,
    path: readonly number[],
    value: unknown,
  ): void {
    this.add(name, path, value)
  }

  private add(
    name: RichSBOMOverlayName<Values>,
    path: readonly number[],
    value: unknown,
    text?: string,
    checked = false,
  ): void {
    const spec = richSBOMScopedSpec(this.registry, name)
    const kinds = RICH_SBOM_SUBJECT_PATHS[spec.subject]
    if (path.length !== kinds.length) {
      throw new Error(`Overlay ${name} names a subject by ${path.length} nodes`)
    }
    this.scopeIndex.delete(name)
    this.generation++
    for (const [at, node] of path.entries()) {
      if (
        !Number.isInteger(node) ||
        node < 0 ||
        node >= this.store.size ||
        this.store.kindOf(node) !== kinds[at]
      ) {
        throw new Error(`Overlay ${name} names ${node} as a ${kinds[at]}`)
      }
    }
    const body =
      spec.references === undefined
        ? undefined
        : richSBOMReferencedSpec(this.registry, name, spec.references)
    if (!checked && (!spec.isValue(value) || (body && !body.isValue(value)))) {
      throw new RichSBOMOverlayError(
        'O3',
        name,
        `refuses the value ${canonicalJson(value)}`,
      )
    }
    const written = this.heldText(spec.references, text ?? canonicalJson(value))
    let held = this.values.get(name)
    if (!held) {
      held = {
        paths: new FixedListIndex(kinds.length),
        texts: [],
        values: [],
        more: new Map(),
      }
      this.values.set(name, held)
    }
    const known = held.paths.size
    const id = held.paths.intern(path)
    if (id === known) {
      held.texts.push(written)
      held.values.push(value)
      return
    }
    const more = held.more.get(id)
    if (more) {
      more.set(written, value)
      return
    }
    const before = held.values[id]
    if (held.texts[id] === written) {
      held.values[id] = value
      return
    }
    if (spec.repeatable) {
      held.more.set(
        id,
        new Map([
          [heldText(held, id), before],
          [written, value],
        ]),
      )
      return
    }
    const merged = spec.merge?.([before, value])
    if (merged === undefined) {
      throw new RichSBOMOverlayError(
        'O3',
        name,
        `has two values for one ${spec.subject}`,
      )
    }
    if (!spec.isValue(merged) || (body && !body.isValue(merged))) {
      throw new RichSBOMOverlayError(
        'O3',
        name,
        `merges to ${canonicalJson(merged)}, which its spec refuses`,
      )
    }
    held.texts[id] = this.heldText(spec.references, canonicalJson(merged))
    held.values[id] = merged
  }
}

export async function composeRichSBOMOverlays<P, Values>(
  registry: RichSBOMRegistry<Values>,
  idOf: (id: P) => string,
  ...parts: RichSBOMOverlays<P, Values>[]
): Promise<RichSBOMOverlays<P, Values>> {
  const composed = new RichSBOMOverlays(new RichSBOMStore(idOf), registry)
  for (const part of parts) {
    part.copyTo(composed, await composed.store.addStore(part.store))
  }
  return composed
}
// Positions in `from`'s document: the dependencies cut out of each workspace,
// by the workspace's position.
export type RichSBOMCut = ReadonlyMap<number, readonly number[]>

export type RichSBOMRebinding = {
  // Dependencies left unbound, with what lies below them, because two new
  // dependencies read alike to them: each once per group or unreached.
  ambiguous: number
}

/** `to`'s store must be `from`'s graph with `cut` cut out (§6). */
export async function rebindRichSBOMOverlays<P, Q, Values>(
  from: RichSBOMOverlays<P, Values>,
  to: RichSBOMOverlays<Q, Values>,
  cut: RichSBOMCut,
): Promise<RichSBOMRebinding> {
  const subjects = new Map<string, number>()
  const before = await bindingSide(from.store, subjects)
  const after = await bindingSide(to.store, subjects)
  const cutOf = new Map<number, Set<number>>()
  for (const [workspace, dependencies] of cut) {
    cutOf.set(
      before.nodeOf(workspace, 'workspace'),
      new Set(dependencies.map(at => before.nodeOf(at, 'dependency'))),
    )
  }
  let ambiguous = 0
  // Keyed by path prefix, not node: a shared node may rebind differently in
  // each context.
  const nodes = new Map<string, number>()
  const unreachedOf = new Map<string, Map<number, number>>()
  const memberDependencies = new Map<string, number[]>()
  const producers = new Map<string, number>()
  for (const producer of after.numbering.table('producer')) {
    producers.set(after.producerKey(producer), producer)
  }
  for (const producer of before.numbering.table('producer')) {
    const now = producers.get(before.producerKey(producer))
    if (now === undefined) {
      continue
    }
    nodes.set(`${producer}`, now)
    const workspaces = new Map<string, number>()
    for (const workspace of after.workspaces(now)) {
      workspaces.set(after.rootKey(workspace), workspace)
    }
    for (const workspace of before.workspaces(producer)) {
      const nowWorkspace = workspaces.get(before.rootKey(workspace))
      if (nowWorkspace === undefined) {
        continue
      }
      const workspacePath = `${producer},${workspace}`
      nodes.set(workspacePath, nowWorkspace)
      const cutHere = cutOf.get(workspace) ?? NOTHING_CUT
      const unreached = {
        old: { roots: before.unreached(workspace), replaced: NOTHING_REPLACED },
        now: {
          roots: after.unreached(nowWorkspace),
          replaced: NOTHING_REPLACED,
        },
      }
      const groupPairs: {
        memberPath: string
        groupPath: string
        old: Trees
        now: Trees
      }[] = []
      const members = new Map<string, number>()
      for (const member of after.members(nowWorkspace)) {
        members.set(after.memberKey(member), member)
      }
      for (const member of before.members(workspace)) {
        const nowMember = members.get(before.memberKey(member))
        if (nowMember === undefined) {
          continue
        }
        const memberPath = `${workspacePath},${member}`
        nodes.set(memberPath, nowMember)
        const groups = before.groups(member)
        const nowGroups = after.groups(nowMember)
        for (const [at, group] of groups.entries()) {
          const nowGroup = nowGroups[at]
          if (nowGroup === undefined) {
            continue
          }
          const groupPath = `${memberPath},${group}`
          nodes.set(groupPath, nowGroup)
          groupPairs.push({
            memberPath,
            groupPath,
            old: {
              roots: before.direct(group),
              replaced: before.replacements(group),
            },
            now: {
              roots: after.direct(nowGroup),
              replaced: after.replacements(nowGroup),
            },
          })
        }
      }
      // Trees read with no replacements share one refinement: classes over a
      // larger graph closed under its edges are the same.
      const plain = [unreached, ...groupPairs].filter(
        ({ old, now }) => !old.replaced.size && !now.replaced.size,
      )
      let plainReadings: Promise<AlikeReadings> | undefined
      const readingsOf = (old: Trees, now: Trees) =>
        old.replaced.size || now.replaced.size
          ? alikeReadings(before, old, after, now, cutHere)
          : (plainReadings ??= alikeReadings(
              before,
              {
                roots: plain.flatMap(trees => trees.old.roots),
                replaced: NOTHING_REPLACED,
              },
              after,
              {
                roots: plain.flatMap(trees => trees.now.roots),
                replaced: NOTHING_REPLACED,
              },
              cutHere,
            ))
      const unreachedRead = await sideBySide(
        before,
        unreached.old,
        after,
        unreached.now,
        cutHere,
        await readingsOf(unreached.old, unreached.now),
      )
      ambiguous += unreachedRead.ambiguous
      unreachedOf.set(workspacePath, unreachedRead.bound)
      for (const { memberPath, groupPath, old, now } of groupPairs) {
        const read = await sideBySide(
          before,
          old,
          after,
          now,
          cutHere,
          await readingsOf(old, now),
        )
        ambiguous += read.ambiguous
        for (const [oldNode, nowNode] of read.bound) {
          nodes.set(`${groupPath}|${oldNode}`, nowNode)
          // Groups reading one dependency differently make it several.
          const key = `${memberPath}|${oldNode}`
          const bound = memberDependencies.get(key) ?? []
          if (!bound.includes(nowNode)) {
            bound.push(nowNode)
            memberDependencies.set(key, bound)
          }
        }
      }
    }
  }
  const packages = new Map<string, number>()
  for (const pkg of after.numbering.table('package')) {
    packages.set(after.packageId(pkg), pkg)
  }
  const nowPackages = new Map<number, number>()
  for (const pkg of before.numbering.table('package')) {
    const now = packages.get(before.packageId(pkg))
    if (now !== undefined) {
      nowPackages.set(pkg, now)
    }
  }
  const rebound = (path: readonly number[], kinds: readonly RichSBOMKind[]) => {
    const memberDependency = kinds === RICH_SBOM_SUBJECT_PATHS.memberDependency
    const mapped: (number | undefined)[] = []
    let bound: number[] | undefined
    let prefix = ''
    let workspace = ''
    for (const [at, node] of path.entries()) {
      const above = prefix
      prefix = at ? `${prefix},${node}` : `${node}`
      if (at === 1) {
        workspace = prefix
      }
      switch (kinds[at]) {
        case 'package':
          mapped.push(nowPackages.get(node))
          break
        case 'dependency':
          if (memberDependency) {
            bound = memberDependencies.get(`${above}|${node}`)
            mapped.push(bound?.[0] ?? unreachedOf.get(workspace)?.get(node))
          } else {
            mapped.push(nodes.get(`${above}|${node}`))
          }
          break
        default:
          mapped.push(nodes.get(prefix))
      }
    }
    return { mapped, bound }
  }
  for (const name of from.names) {
    const spec = richSBOMScopedSpec(from.registry, name)
    const kinds = RICH_SBOM_SUBJECT_PATHS[spec.subject]
    for (const path of from.subjects(name)) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const { mapped, bound } = rebound(path, kinds)
      if (mapped.some(node => node === undefined)) {
        continue
      }
      const now = mapped.map(node => node ?? -1)
      const values = spec.repeatable
        ? from.all(name, path)
        : [from.get(name, path)]
      const above = now.slice(0, -1)
      for (const target of bound ?? [now.at(-1) ?? -1]) {
        for (const value of values) {
          to.state(name, [...above, target], value)
        }
      }
    }
  }
  return { ambiguous }
}

// `subjects` numbers packages and members by identity, shared by both sides.
async function bindingSide<P>(
  store: RichSBOMStore<P>,
  subjects: Map<string, number>,
) {
  const numbering = await store.numbering()
  const nodeOf = (position: number, kind: RichSBOMKind) => {
    const node = numbering.nodeAt(position)
    if (node === undefined || store.kindOf(node) !== kind) {
      throw new Error(`Position ${position} is not a ${kind}`)
    }
    return node
  }
  const targets = (node: number, kind: RichSBOMKind, slot: number) => {
    if (store.kindOf(node) !== kind) {
      throw new Error(`Node ${node} is not a ${kind}`)
    }
    return Array.from(store.targetsOf(node, slot))
  }
  const one = (node: number, kind: RichSBOMKind, slot: number) => {
    const [target] = targets(node, kind, slot)
    if (target === undefined) {
      throw new Error(`Node ${node} has no edge in slot ${slot}`)
    }
    return target
  }
  const identity = (node: number, kind: RichSBOMKind, field: string) => {
    if (store.kindOf(node) !== kind) {
      throw new Error(`Node ${node} is not a ${kind}`)
    }
    return store.identity(node, field)
  }
  const required = (node: number, kind: RichSBOMKind, field: string) => {
    const text = identity(node, kind, field)
    if (text === undefined) {
      throw new Error(`Node ${node} has no ${field}`)
    }
    return text
  }
  // Rebinding reads each dependency once per tree reaching it.
  const dependsOn = new Map<number, readonly number[]>()
  const subjectOfDependency = new Map<number, number>()
  const memberKey = (member: number) => required(member, 'member', 'key')
  const packageId = (pkg: number) => required(pkg, 'package', 'id')
  return {
    numbering,
    nodeOf,
    producerKey: (producer: number) =>
      canonicalJson([
        required(producer, 'producer', 'tool'),
        identity(producer, 'producer', 'source') ?? null,
      ]),
    workspaces: (producer: number) =>
      targets(producer, 'producer', PRODUCER_WORKSPACES),
    rootKey: (workspace: number) =>
      memberKey(one(workspace, 'workspace', WORKSPACE_ROOT)),
    members: (workspace: number) =>
      targets(workspace, 'workspace', WORKSPACE_MEMBERS),
    unreached: (workspace: number) =>
      targets(workspace, 'workspace', WORKSPACE_UNREACHED),
    memberKey,
    groups: (member: number) => targets(member, 'member', MEMBER_GROUPS),
    direct: (group: number) => targets(group, 'dependencyGroup', GROUP_DIRECT),
    replacements: (group: number) =>
      new Map(
        targets(group, 'dependencyGroup', GROUP_REPLACEMENTS).map(
          replacement => [
            one(replacement, 'replacement', REPLACEMENT_FROM),
            one(replacement, 'replacement', REPLACEMENT_TO),
          ],
        ),
      ),
    dependsOn: (dependency: number) => {
      let found = dependsOn.get(dependency)
      if (!found) {
        found = targets(dependency, 'dependency', DEPENDENCY_DEPENDS_ON)
        dependsOn.set(dependency, found)
      }
      return found
    },
    subjectOf: (dependency: number) => {
      let found = subjectOfDependency.get(dependency)
      if (found === undefined) {
        const subject = one(dependency, 'dependency', DEPENDENCY_SUBJECT)
        const key =
          store.kindOf(subject) === 'member'
            ? `member:${memberKey(subject)}`
            : `package:${packageId(subject)}`
        found = subjects.get(key) ?? subjects.size
        subjects.set(key, found)
        subjectOfDependency.set(dependency, found)
      }
      return found
    },
    packageId,
  }
}

type BindingSide = Awaited<ReturnType<typeof bindingSide<unknown>>>

type Trees = {
  roots: readonly number[]
  replaced: ReadonlyMap<number, number>
}

const NOTHING_CUT: ReadonlySet<number> = new Set()
const NOTHING_REPLACED: ReadonlyMap<number, number> = new Map()

// Edges go through the trees' replacements; roots are read as they are.
function readerOf({ replaced }: Trees): (node: number) => number {
  return node => replaced.get(node) ?? node
}

async function sideBySide(
  before: BindingSide,
  old: Trees,
  after: BindingSide,
  now: Trees,
  cut: ReadonlySet<number>,
  { oldClass, nowClass }: AlikeReadings,
): Promise<{ bound: Map<number, number>; ambiguous: number }> {
  const bound = new Map<number, number>()
  const pairs: [number, number][] = []
  const readOld = readerOf(old)
  const readNow = readerOf(now)
  // A class's one new dependency, or -1 where it has two.
  const byClass = new Map<number, number>()
  const ambiguous = new Set<number>()
  const match = (
    oldNodes: readonly number[],
    nowNodes: readonly number[],
    oldRead: (node: number) => number,
    nowRead: (node: number) => number,
  ) => {
    byClass.clear()
    for (const node of nowNodes) {
      const read = nowRead(node)
      const found = nowClass(read)
      const known = byClass.get(found)
      byClass.set(found, known === undefined || known === read ? read : -1)
    }
    for (const node of oldNodes) {
      const read = oldRead(node)
      if (cut.has(read)) {
        continue
      }
      const counterpart = byClass.get(oldClass(read))
      if (counterpart === -1) {
        ambiguous.add(read)
      } else if (counterpart !== undefined) {
        pairs.push([read, counterpart])
      }
    }
  }
  const identity = (node: number) => node
  match(old.roots, now.roots, identity, identity)
  for (let pair = pairs.pop(); pair; pair = pairs.pop()) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    const [oldNode, nowNode] = pair
    const known = bound.get(oldNode)
    if (known !== undefined) {
      if (known !== nowNode) {
        throw new Error(
          `Dependency ${oldNode} is two dependencies after the cut`,
        )
      }
      continue
    }
    bound.set(oldNode, nowNode)
    match(before.dependsOn(oldNode), after.dependsOn(nowNode), readOld, readNow)
  }
  let unbound = 0
  for (const read of ambiguous) {
    if (!bound.has(read)) {
      unbound++
    }
  }
  return { bound, ambiguous: unbound }
}

type AlikeReadings = {
  oldClass: (dependency: number) => number
  nowClass: (dependency: number) => number
}

// Readings are alike by §5's one rule over both sides' trees at once, the
// old trees with the cut left out.
async function alikeReadings(
  before: BindingSide,
  old: Trees,
  after: BindingSide,
  now: Trees,
  cut: ReadonlySet<number>,
): Promise<AlikeReadings> {
  const subjectOf: number[] = []
  const edges = new RankableEdges()
  const indexed = async (
    side: BindingSide,
    { roots }: Trees,
    read: (node: number) => number,
    skip: ReadonlySet<number>,
  ) => {
    const base = subjectOf.length
    const index = new Map<number, number>()
    const order: number[] = []
    const visit = (dependency: number) => {
      let at = index.get(dependency)
      if (at === undefined) {
        at = base + order.length
        index.set(dependency, at)
        order.push(dependency)
      }
      return at
    }
    for (const root of roots) {
      if (!skip.has(root)) {
        visit(root)
      }
    }
    for (const dependency of order) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      for (const child of side.dependsOn(dependency)) {
        const target = read(child)
        if (!skip.has(target)) {
          edges.target(visit(target))
        }
      }
      edges.endList(false)
      edges.endNode()
      subjectOf.push(side.subjectOf(dependency))
    }
    return readIndex(index)
  }
  const oldIndex = await indexed(before, old, readerOf(old), cut)
  const nowIndex = await indexed(after, now, readerOf(now), NOTHING_CUT)
  const classes = await rankInOrder({
    size: subjectOf.length,
    compareFirst: (a, b) => (subjectOf[a] ?? -1) - (subjectOf[b] ?? -1),
    ...edges.arrays(),
  })
  return {
    oldClass: dependency => classes[oldIndex(dependency)] ?? -1,
    nowClass: dependency => classes[nowIndex(dependency)] ?? -1,
  }
}

function readIndex(index: ReadonlyMap<number, number>) {
  return (dependency: number) => {
    const at = index.get(dependency)
    if (at === undefined) {
      throw new Error(`Dependency ${dependency} is not read`)
    }
    return at
  }
}

function isNodeOf<Q, Kind extends RichSBOMKind>(
  node: RichSBOMNodeInput<Q>,
  kind: Kind,
): node is Extract<RichSBOMNodeInput<Q>, { kind: Kind }> {
  return node.kind === kind
}
