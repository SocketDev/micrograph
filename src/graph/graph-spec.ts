import { compareCodeUnits, isJsonValue } from '../util/canonical-json.js'
import { GRAPH_MAX_DEPTH, iJsonStringBreak, nestsDeeperThan } from '../util/i-json.js'

export type GraphArity = 'one' | 'optional' | 'ordered' | 'set'

export type GraphSlot = {
  readonly role: string
  // The record member that holds the slot in this form.
  readonly name: string
  // The member's short key in the micrograph.
  readonly key: string
  readonly arity: GraphArity
  // A record of the form always has it, empty or not.
  readonly required: boolean
  readonly target: string
  readonly targetKind: number
}

export type GraphParseStep =
  { readonly string: number } | { readonly slot: number }

export type GraphForm = {
  readonly index: number
  readonly name: string
  readonly slots: readonly GraphSlot[]
  // One per flag field of the kind.
  readonly flags: readonly boolean[]
  readonly parse: readonly GraphParseStep[]
  readonly required: readonly string[]
  readonly allowed: ReadonlySet<string>
}

export type GraphStringField = {
  readonly name: string
  readonly key: string
  readonly optional: boolean
  // Given to the builder as a host value, written as the host's string.
  readonly host: boolean
}

export type GraphIdentityField =
  { readonly string: number } | { readonly flag: number }

export type GraphKind = {
  readonly index: number
  readonly name: string
  readonly block: number
  readonly blockKey: string
  readonly strings: readonly GraphStringField[]
  readonly flagNames: readonly string[]
  readonly flagKeys: readonly string[]
  // Each member a record of the kind may have, by name: its short key.
  readonly keys: ReadonlyMap<string, string>
  readonly identity: readonly GraphIdentityField[]
  readonly roles: readonly string[]
  readonly arities: readonly GraphArity[]
  readonly forms: readonly GraphForm[]
  readonly defaultForm: GraphForm
  readonly discriminators: readonly string[]
  // Whether a cycle of kinds passes through it.
  readonly cyclic: boolean
}

export type GraphBreak = { readonly rule: string; readonly detail: string }

export type GraphTargets = ArrayLike<number> & Iterable<number>

export type GraphNodeAccess = {
  kindOf(node: number): number
  formOf(node: number): GraphForm
  targetsOf(node: number, slot: number): GraphTargets
  // Equal exactly when the strings are.
  stringOf(node: number, column: number): unknown
}

export type GraphNodeTest =
  | { readonly check: 'nonEmpty'; readonly slot: number }
  | { readonly check: 'listedIn'; readonly slot: number; readonly list: number }
  | { readonly check: 'distinctBy'; readonly slot: number; readonly field: number }
  | { readonly check: 'distinctByUnlessAlike'; readonly slot: number; readonly field: number }
  | { readonly check: 'functionalPairs'; readonly slot: number; readonly from: number; readonly to: number }
  | { readonly check: 'twoOfOne'; readonly from: number; readonly to: number; readonly via: number }

// How `distinctByUnlessAlike` takes two alike targets of one name: a reader
// merges them, a validator reports W8 and the rule both.
export type GraphAlike = 'merge' | 'break'

export type GraphNodeRule = {
  readonly rule: string
  readonly detail: string
  readonly builder: boolean
  readonly test: GraphNodeTest
  readonly check: (
    nodes: GraphNodeAccess,
    node: number,
    alike: GraphAlike,
  ) => GraphBreak | undefined
}

// A trie of slot paths: each step's targets in turn, every branch below a
// target before the next target.
export type GraphPathTrie = {
  readonly slot: number
  readonly leaf: boolean
  readonly below: readonly GraphPathTrie[]
}

export type GraphWalk = {
  readonly name: string
  readonly from: number
  readonly roots: number
  readonly step: number
  readonly node: number
  readonly rewrite:
    | { readonly slot: number; readonly from: number; readonly to: number }
    | undefined
  // A node whose `via` names an `into` continues the walk from every walk
  // source the `into` lists in `enter`, or from those `match` names alike.
  readonly cross: GraphCrossing | undefined
  // Flags of a node or source whose list may not be all, and is not.
  readonly unresolved: GraphWalkFlag | undefined
  readonly incomplete: GraphWalkFlag | undefined
}

/** A walk flag's index among the flags of `node` and of `from`, where each declares it. */
export type GraphWalkFlag = {
  readonly node: number | undefined
  readonly from: number | undefined
}

export type GraphCrossing = {
  readonly via: number
  readonly into: number
  readonly enter: number
  readonly match: number
}

export type GraphSubjectLevel =
  | { readonly type: 'block'; readonly kind: number }
  | { readonly type: 'slot'; readonly slot: number; readonly kind: number }
  | { readonly type: 'walk'; readonly walk: GraphWalk; readonly kind: number }
  | {
      readonly type: 'union'
      readonly parts: readonly (
        | { readonly each: number; readonly walk: GraphWalk }
        | { readonly level: number; readonly walk: GraphWalk }
      )[]
      readonly kind: number
    }
  | {
      readonly type: 'reach'
      readonly roots: readonly GraphPathTrie[]
      readonly step: number
      readonly collect: readonly GraphPathTrie[]
      readonly reached: number
      readonly kind: number
    }

export type GraphSubject = {
  readonly name: string
  readonly levels: readonly GraphSubjectLevel[]
  readonly kinds: readonly string[]
  readonly keys: readonly string[]
}

export type GraphLiftForm = 'end' | 'level' | 'reach' | 'name'

export type GraphLift =
  | { readonly from: string; readonly to: string; readonly form: 'end' | 'level' | 'reach' }
  | { readonly from: string; readonly to: string; readonly form: 'name'; readonly slot: number }

export type GraphDomain = {
  readonly walk: string
  readonly package: number
  readonly dependencies: { readonly kind: number; readonly slot: number }
  readonly uses?: string
  readonly unreached?: string
  readonly workspace?: string
  readonly reads?: string
}

export type GraphEdgeSet = {
  readonly rule: string
  readonly edges: readonly {
    readonly kind: number
    readonly slot: number
    readonly form: number | undefined
    readonly withinCycle: boolean
  }[]
}

export function graphEdgeIn(
  set: GraphEdgeSet,
  kind: number,
  form: number,
  slot: number,
): GraphEdgeSet['edges'][number] | undefined {
  return set.edges.find(
    edge =>
      edge.kind === kind &&
      edge.slot === slot &&
      (edge.form === undefined || edge.form === form),
  )
}

export type GraphReachedWithin = {
  readonly rule: string
  readonly scope: number
  readonly within: number
  readonly listed: readonly GraphPathTrie[]
  readonly own: readonly GraphPathTrie[]
  readonly step: number
  readonly kind: number
  readonly form: number
  readonly target: number
}

export type GraphNumbering = {
  readonly rule: string
  readonly kind: number
  readonly step: number
  readonly roots: readonly GraphPathTrie[]
}

export type GraphMatch =
  | { readonly identity: readonly number[]; readonly via: number | undefined }
  | { readonly position: true }

export type GraphRebinding = {
  readonly match: ReadonlyMap<number, GraphMatch>
  // By the kind of node a walk reads: the slot its reading stands for.
  readonly via: ReadonlyMap<number, number>
  // The kinds subject paths pass through, which a cut may sit beneath.
  readonly prefixes: ReadonlySet<number>
}

export type GraphValueType =
  | {
      // `shared`: an item of the type's own space (§8 Items).
      readonly type: 'ref' | 'shared'
      readonly name: string
      readonly value: GraphValueType
    }
  | { readonly type: 'string' }
  // Lowercase hex digits, a byte's two at a time; written base64 (§8).
  | { readonly type: 'hex' }
  | { readonly type: 'natural' }
  | { readonly type: 'true' }
  | { readonly type: 'boolean' }
  | { readonly type: 'enum'; readonly values: readonly string[] }
  | { readonly type: 'map'; readonly values: GraphValueType }
  | { readonly type: 'list'; readonly items: GraphValueType }
  | { readonly type: 'json' }
  | {
      // A value is written as the first alternative that accepts it.
      readonly type: 'union'
      readonly alternatives: ReadonlyMap<string, GraphValueType>
    }
  | {
      readonly type: 'object'
      readonly properties: ReadonlyMap<string, GraphValueType>
      readonly required: readonly string[]
    }

export type GraphDeclaredOverlay = {
  readonly name: string
  readonly subject: string
  readonly repeatable: boolean
  readonly value: GraphValueType
  // `agree`: values that meet on one subject must be equal.
  readonly merge: 'agree'
  readonly written: boolean
}

// The members every micrograph and its overlay records have (§3, §8).
export const GRAPH_HEADER_MEMBERS: readonly string[] = ['spec', 'version']
export const GRAPH_DECLARATION_MEMBERS: readonly string[] = [
  'name',
  'subject',
  'repeatable',
  'shared',
  'value',
  'uses',
]
export const GRAPH_CHUNK_MEMBERS: readonly string[] = ['name', 'declaration', 'value']
export const GRAPH_OVERLAY_MEMBERS: readonly string[] = [
  'name',
  'declaration',
  'scope',
  'subjects',
  'values',
  'column',
  'lengths',
  'at',
  'entries',
]

// A block of records of no node kind, and its records' members' short keys.
export type GraphRecordBlock = {
  readonly name: string
  readonly key: string
  readonly keys: ReadonlyMap<string, string>
}

export type GraphSpec = {
  readonly name: string
  readonly version: number
  // The member naming a builder input's kind.
  readonly inputTypeMember: string
  readonly rules: GraphRuleNames
  readonly kinds: readonly GraphKind[]
  readonly kindIndex: ReadonlyMap<string, number>
  readonly blocks: readonly number[]
  readonly declarations: GraphRecordBlock
  readonly chunks: GraphRecordBlock
  readonly overlays: GraphRecordBlock
  readonly roots: number
  readonly stringColumns: number
  readonly nodeRules: readonly (readonly GraphNodeRule[])[]
  readonly cycles: GraphEdgeSet
  readonly references: GraphEdgeSet
  readonly reachedWithin: GraphReachedWithin | undefined
  readonly numbering: GraphNumbering | undefined
  readonly walks: ReadonlyMap<string, GraphWalk>
  readonly subjects: ReadonlyMap<string, GraphSubject>
  readonly lifts: readonly GraphLift[]
  readonly domain: GraphDomain | undefined
  readonly rebinding: GraphRebinding | undefined
  readonly extensions: readonly GraphExtensionUse[]
  // The spec's JSON text: the native build compiles this, not the fields above.
  readonly source: string
}

export type GraphExtensionUse = {
  readonly name: string
  readonly rule: string
  readonly params: ReadonlyMap<string, string | readonly string[]>
}

export type GraphRuleNames = {
  readonly header: string
  readonly version: string
  readonly record: string
  readonly member: string
  readonly target: string
  readonly form: string
  readonly emptyList: string
  readonly lists: string
  readonly blocks: string
  readonly shared: string
  readonly reachable: string
}

export class GraphSpecError extends Error {}

export function graphKindAt(spec: GraphSpec, kind: number): GraphKind {
  const found = spec.kinds[kind]
  if (!found) {
    throw new Error(`No ${spec.name} kind ${kind}`)
  }
  return found
}

/** The key a record writes a member under (§3). */
export function graphMemberKey(keys: ReadonlyMap<string, string>, member: string): string {
  const key = keys.get(member)
  if (key === undefined) {
    throw new GraphSpecError(`The spec gives ${member} no key`)
  }
  return key
}

type Json = { readonly [name: string]: unknown }

function fail(where: string, detail: string): never {
  throw new GraphSpecError(`Spec ${where}: ${detail}`)
}

function isJson(value: unknown): value is Json {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function object(value: unknown, where: string): Json {
  return isJson(value) ? value : fail(where, 'is no object')
}

function list(value: unknown, where: string): readonly unknown[] {
  return Array.isArray(value) ? value : fail(where, 'is no list')
}

function text(value: unknown, where: string): string {
  return typeof value === 'string' ? value : fail(where, 'is no string')
}

function texts(value: unknown, where: string): string[] {
  return list(value, where).map((entry, at) => text(entry, `${where}[${at}]`))
}

function flag(value: unknown, where: string, absent: boolean): boolean {
  if (value === undefined) {
    return absent
  }
  return typeof value === 'boolean' ? value : fail(where, 'is no boolean')
}

function named(
  names: readonly string[],
  name: string,
  what: string,
  where: string,
): number {
  const found = names.indexOf(name)
  return found >= 0 ? found : fail(where, `names no ${what} ${name}`)
}

function arity(value: unknown, where: string): GraphArity {
  switch (value) {
    case 'one':
    case 'optional':
    case 'ordered':
    case 'set':
      return value
    default:
      return fail(where, 'is no arity')
  }
}

function entries(value: unknown, where: string): [string, unknown][] {
  return Object.entries(object(value, where))
}

type RawSlot = {
  role: string
  arity: GraphArity
  required: boolean
  target: string | undefined
}

type RawKind = {
  name: string
  keys: ReadonlyMap<string, string>
  strings: GraphStringField[]
  flagNames: string[]
  identity: GraphIdentityField[]
  slots: RawSlot[]
  forms: Json[]
  defaultForm: string | undefined
}

function rawKind(value: unknown, where: string): RawKind {
  const kind = object(value, where)
  const keys = keyMap(kind['keys'], `${where}.keys`)
  const keyOf = (name: string) =>
    keys.get(name) ?? fail(`${where}.keys`, `gives ${name} no key`)
  const strings: GraphStringField[] = []
  const flagNames: string[] = []
  const identity: GraphIdentityField[] = []
  for (const [at, entry] of list(
    kind['identity'],
    `${where}.identity`,
  ).entries()) {
    const field = object(entry, `${where}.identity[${at}]`)
    const name = text(field['name'], `${where}.identity[${at}].name`)
    if (field['type'] === 'flag') {
      identity.push({ flag: flagNames.push(name) - 1 })
    } else if (field['type'] === 'string') {
      identity.push({
        string:
          strings.push({
            name,
            key: keyOf(name),
            optional: flag(field['optional'], `${where}.${name}`, false),
            host: flag(field['host'], `${where}.${name}`, false),
          }) - 1,
      })
    } else {
      fail(`${where}.${name}`, 'has no type of string or flag')
    }
  }
  const slots = list(kind['slots'], `${where}.slots`).map((entry, at) => {
    const slot = object(entry, `${where}.slots[${at}]`)
    const target = slot['target']
    const slotArity = arity(slot['arity'], `${where}.slots[${at}].arity`)
    return {
      role: text(slot['role'], `${where}.slots[${at}].role`),
      arity: slotArity,
      required:
        slotArity === 'one' ||
        (slotArity !== 'optional' &&
          flag(slot['required'], `${where}.slots[${at}].required`, false)),
      target:
        target === undefined ? undefined : text(target, `${where}.target`),
    }
  })
  const forms =
    kind['forms'] === undefined
      ? []
      : list(kind['forms'], `${where}.forms`).map((form, at) =>
          object(form, `${where}.forms[${at}]`),
        )
  const defaultForm = kind['defaultForm']
  return {
    name: text(kind['name'], `${where}.name`),
    keys,
    strings,
    flagNames,
    identity,
    slots,
    forms,
    defaultForm:
      defaultForm === undefined
        ? undefined
        : text(defaultForm, `${where}.defaultForm`),
  }
}

// Short keys are declared, never derived, so a released key never changes.
function keyMap(value: unknown, where: string): ReadonlyMap<string, string> {
  const keys = new Map<string, string>()
  const taken = new Set<string>()
  for (const [name, key] of entries(value, where)) {
    const short = text(key, `${where}.${name}`)
    if (!short) {
      fail(`${where}.${name}`, 'is empty')
    }
    if (taken.has(short)) {
      fail(`${where}.${name}`, `repeats the key ${short}`)
    }
    taken.add(short)
    keys.set(name, short)
  }
  return keys
}

function recordBlock(
  value: unknown,
  where: string,
  members: readonly string[],
): GraphRecordBlock {
  const block = object(value, where)
  const keys = keyMap(block['keys'], `${where}.keys`)
  for (const member of members) {
    if (!keys.has(member)) {
      fail(`${where}.keys`, `gives ${member} no key`)
    }
  }
  for (const name of keys.keys()) {
    named(members, name, 'member', `${where}.keys`)
  }
  return {
    name: text(block['name'], `${where}.name`),
    key: text(block['key'], `${where}.key`),
    keys,
  }
}

type RawBlock = { readonly kind: string; readonly key: string }

function compileKinds(raw: readonly RawKind[], blocks: readonly RawBlock[]) {
  const kindIndex = new Map<string, number>()
  for (const [index, kind] of raw.entries()) {
    if (kindIndex.has(kind.name)) {
      fail(`kind ${kind.name}`, 'is named twice')
    }
    kindIndex.set(kind.name, index)
  }
  const indexOf = (name: string, where: string) =>
    kindIndex.get(name) ?? fail(where, `names no kind ${name}`)
  const kinds: GraphKind[] = raw.map((kind, index) => {
    const where = `kind ${kind.name}`
    const formsOf: Json[] = kind.forms.length
      ? kind.forms
      : [{ name: kind.name }]
    const drafts = formsOf.map((form, formIndex): GraphForm => {
      const name = text(form['name'], `${where}.forms[${formIndex}].name`)
      const members =
        form['members'] === undefined
          ? {}
          : object(form['members'], `${where}.${name}.members`)
      const roles = kind.slots.map(({ role }) => role)
      for (const member of Object.keys(members)) {
        named(roles, member, 'slot', `${where}.${name}.members`)
      }
      const slots = kind.slots.map((slot): GraphSlot => {
        const member = Object.hasOwn(members, slot.role) ? members[slot.role] : undefined
        const named =
          member === undefined
            ? undefined
            : object(member, `${where}.${name}.${slot.role}`)
        const target = named
          ? text(named['target'], `${where}.${name}.${slot.role}.target`)
          : (slot.target ?? fail(`${where}.${slot.role}`, 'has no target'))
        const written = named
          ? text(named['name'], `${where}.${name}.${slot.role}.name`)
          : slot.role
        return {
          role: slot.role,
          name: written,
          key: kind.keys.get(written) ?? '',
          arity: slot.arity,
          required: slot.required,
          target,
          targetKind: indexOf(target, `${where}.${slot.role}`),
        }
      })
      const set = new Set(
        form['flags'] === undefined
          ? []
          : texts(form['flags'], `${where}.${name}.flags`),
      )
      for (const flagName of set) {
        named(kind.flagNames, flagName, 'flag', `${where}.${name}.flags`)
      }
      const absent = new Set(
        form['absent'] === undefined
          ? []
          : texts(form['absent'], `${where}.${name}.absent`),
      )
      for (const role of absent) {
        named(roles, role, 'slot', `${where}.${name}.absent`)
      }
      const parseRoles =
        form['parse'] === undefined
          ? roles
          : texts(form['parse'], `${where}.${name}.parse`)
      const parse: GraphParseStep[] = kind.strings.map((_, string) => ({
        string,
      }))
      for (const role of parseRoles) {
        const slot = named(roles, role, 'slot', `${where}.${name}.parse`)
        if (!absent.has(role)) {
          parse.push({ slot })
        }
      }
      const present = slots.filter(slot => !absent.has(slot.role))
      return {
        index: formIndex,
        name,
        slots,
        flags: kind.flagNames.map(flagName => set.has(flagName)),
        parse,
        required: [
          ...present
            .filter(slot => slot.arity === 'one')
            .map(slot => slot.name),
          ...kind.flagNames.filter(flagName => set.has(flagName)),
        ],
        allowed: new Set([
          ...present.map(slot => slot.name),
          ...kind.flagNames.filter(flagName => set.has(flagName)),
        ]),
      }
    })
    const everywhere = (member: string) =>
      drafts.every(form => form.allowed.has(member))
    const discriminators = [
      ...new Set(
        drafts.flatMap(form =>
          [...form.allowed].filter(member => !everywhere(member)),
        ),
      ),
    ]
    const forms = drafts.map(form => ({
      ...form,
      required: form.required.filter(member => discriminators.includes(member)),
    }))
    const defaultForm =
      kind.defaultForm === undefined
        ? forms[0]
        : forms.find(form => form.name === kind.defaultForm)
    const block = blocks.findIndex(({ kind: name }) => name === kind.name)
    if (block < 0) {
      fail(where, 'is in no block')
    }
    const written = new Set([
      ...kind.strings.map(({ name: string }) => string),
      ...kind.flagNames,
      ...forms.flatMap(form => [...form.allowed]),
    ])
    for (const member of written) {
      if (!kind.keys.has(member)) {
        fail(`${where}.keys`, `gives ${member} no key`)
      }
    }
    for (const member of kind.keys.keys()) {
      if (!written.has(member)) {
        fail(`${where}.keys`, `names no member ${member}`)
      }
    }
    return {
      index,
      name: kind.name,
      block,
      blockKey: blocks[block]?.key ?? '',
      keys: kind.keys,
      strings: kind.strings,
      flagNames: kind.flagNames,
      flagKeys: kind.flagNames.map(
        flagName => kind.keys.get(flagName) ?? fail(`${where}.keys`, `gives ${flagName} no key`),
      ),
      identity: kind.identity,
      roles: kind.slots.map(({ role }) => role),
      arities: kind.slots.map(slot => slot.arity),
      forms,
      defaultForm: defaultForm ?? fail(where, 'has no default form'),
      discriminators,
      cyclic: false,
    }
  })
  const targets = (kind: number) =>
    new Set(
      (kinds[kind]?.forms ?? []).flatMap(form =>
        form.slots.map(slot => slot.targetKind),
      ),
    )
  const reaches = (from: number, to: number) => {
    const seen = new Set<number>()
    const pending = [...targets(from)]
    for (let next = pending.pop(); next !== undefined; next = pending.pop()) {
      if (next === to) {
        return true
      }
      if (!seen.has(next)) {
        seen.add(next)
        pending.push(...targets(next))
      }
    }
    return false
  }
  return {
    kinds: kinds.map((kind, index) => ({
      ...kind,
      cyclic: reaches(index, index),
    })),
    kindIndex,
  }
}

function role(
  kinds: readonly GraphKind[],
  kind: number,
  name: string,
  where: string,
): number {
  const slot = kinds[kind]?.roles.indexOf(name) ?? -1
  return slot >= 0
    ? slot
    : fail(where, `names no slot ${name} of ${kinds[kind]?.name}`)
}

function targetOf(
  kinds: readonly GraphKind[],
  kind: number,
  slot: number,
  where: string,
): number {
  const targets = new Set(
    kinds[kind]?.forms.map(form => form.slots[slot]?.targetKind ?? -1),
  )
  const [target] = targets
  return targets.size === 1 && target !== undefined
    ? target
    : fail(
        where,
        `steps through ${kinds[kind]?.roles[slot]} of ${kinds[kind]?.name} to more than one kind`,
      )
}

function trie(
  kinds: readonly GraphKind[],
  from: number,
  paths: readonly (readonly string[])[],
  where: string,
  ends = new Set<number>(),
): GraphPathTrie[] {
  const branches = new Map<string, string[][]>()
  const leaves = new Set<string>()
  for (const path of paths) {
    const [first, ...rest] = path
    if (first === undefined) {
      fail(where, 'has an empty path')
    }
    if (!branches.has(first)) {
      branches.set(first, [])
    }
    if (rest.length) {
      branches.get(first)?.push(rest)
    } else {
      leaves.add(first)
    }
  }
  return [...branches].map(([name, below]) => {
    const slot = role(kinds, from, name, where)
    const target = targetOf(kinds, from, slot, where)
    if (leaves.has(name)) {
      ends.add(target)
    }
    return {
      slot,
      leaf: leaves.has(name),
      below: trie(kinds, target, below, where, ends),
    }
  })
}

// Paths read as one list of nodes, so they all end at one kind.
function rooted(
  kinds: readonly GraphKind[],
  from: number,
  paths: readonly (readonly string[])[],
  where: string,
  end?: number,
): { tries: GraphPathTrie[]; end: number } {
  const ends = new Set<number>()
  const tries = trie(kinds, from, paths, where, ends)
  const [only] = ends
  if (only === undefined) {
    return fail(where, 'is empty')
  }
  if (ends.size > 1) {
    fail(where, 'end at more than one kind')
  }
  if (end !== undefined && only !== end) {
    fail(where, `end at no ${kinds[end]?.name}`)
  }
  return { tries, end: only }
}

function slotTo(
  kinds: readonly GraphKind[],
  kind: number,
  name: unknown,
  target: number,
  where: string,
): number {
  const slot = role(kinds, kind, text(name, where), where)
  return targetOf(kinds, kind, slot, where) === target
    ? slot
    : fail(where, `leads to no ${kinds[target]?.name}`)
}

function formNamed(
  kinds: readonly GraphKind[],
  kind: number,
  name: unknown,
  where: string,
): number {
  return named(
    kinds[kind]?.forms.map(form => form.name) ?? [],
    text(name, where),
    'form',
    where,
  )
}

// A slot whose target differs between forms leads to `target` in some.
function leadsTo(
  kinds: readonly GraphKind[],
  kind: number,
  slot: number,
  target: number,
  where: string,
): number {
  return canLead(kinds[kind], slot, target)
    ? slot
    : fail(where, `leads to no ${kinds[target]?.name}`)
}

function canLead(kind: GraphKind | undefined, slot: number, target: number): boolean {
  return kind?.forms.some(form => form.slots[slot]?.targetKind === target) ?? false
}

function paths(value: unknown, where: string): string[][] {
  return list(value, where).map((path, at) => texts(path, `${where}[${at}]`))
}

function edgeSet(
  kinds: readonly GraphKind[],
  kindIndex: ReadonlyMap<string, number>,
  value: unknown,
  member: string,
  where: string,
): GraphEdgeSet {
  const spec = object(value, where)
  return {
    rule: text(spec['rule'], `${where}.rule`),
    edges: list(spec[member], `${where}.${member}`).map((entry, at) => {
      const here = `${where}.${member}[${at}]`
      const edge = object(entry, here)
      const kind =
        kindIndex.get(text(edge['kind'], `${here}.kind`)) ??
        fail(`${here}.kind`, 'names no kind')
      const form = edge['form']
      const within = edge['within']
      if (within !== undefined && within !== 'cycle') {
        fail(`${here}.within`, 'is no cycle')
      }
      return {
        kind,
        slot: role(kinds, kind, text(edge['slot'], `${here}.slot`), here),
        form:
          form === undefined
            ? undefined
            : formNamed(kinds, kind, form, `${here}.form`),
        withinCycle: within === 'cycle',
      }
    }),
  }
}

// A builder writing blocks in rank order cannot keep a form's edges alone
// within cycles, and overlapping entries would give one edge two rules. An
// edge to another kind's block needs no entry, as W10 orders none (§4).
function forwardEdges(kinds: readonly GraphKind[], set: GraphEdgeSet): GraphEdgeSet {
  for (const [at, edge] of set.edges.entries()) {
    const here = `references.forward[${at}]`
    const across = (kinds[edge.kind]?.forms ?? []).some(
      form =>
        (edge.form === undefined || form.index === edge.form) &&
        form.slots[edge.slot]?.targetKind !== edge.kind,
    )
    if (across) {
      fail(here, 'is an edge to another kind')
    }
    if (edge.withinCycle && edge.form !== undefined) {
      fail(`${here}.form`, 'limits an edge within a cycle to one form')
    }
    const overlapped = set.edges.slice(0, at).findIndex(
      other =>
        other.kind === edge.kind &&
        other.slot === edge.slot &&
        (other.form === undefined ||
          edge.form === undefined ||
          other.form === edge.form),
    )
    if (overlapped !== -1) {
      fail(here, `overlaps references.forward[${overlapped}]`)
    }
  }
  return set
}

type DeclaredTypes = {
  readonly types: ReadonlyMap<string, unknown>
  readonly shared: ReadonlySet<string>
}

export type GraphNamedValueType = Extract<GraphValueType, { type: 'ref' | 'shared' }>

type NamedResolver = (name: string, where: string) => GraphNamedValueType

function setResolver(
  declared: DeclaredTypes,
  resolving: ReadonlySet<string>,
): NamedResolver {
  return (name, where) => {
    if (resolving.has(name)) {
      fail(where, `names type ${name} within itself`)
    }
    return {
      type: declared.shared.has(name) ? 'shared' : 'ref',
      name,
      value: valueType(
        declared.types.get(name) ?? fail(where, `names no type ${name}`),
        setResolver(declared, new Set([...resolving, name])),
        `type ${name}`,
      ),
    }
  }
}

function valueType(
  value: unknown,
  named: NamedResolver,
  where: string,
  canonical = false,
): GraphValueType {
  const spec = object(value, where)
  const ref = spec['ref']
  if (ref !== undefined) {
    return named(text(ref, `${where}.ref`), where)
  }
  const below = (member: unknown, at: string) =>
    valueType(member, named, at, canonical)
  switch (spec['type']) {
    case 'string':
    case 'hex':
    case 'natural':
    case 'true':
    case 'boolean':
    case 'json':
      return { type: spec['type'] }
    case 'union': {
      // A document's canonical JSON keeps no other order, and a JS object
      // lists integer-like names first.
      const listed = entries(spec['alternatives'], `${where}.alternatives`)
      if (canonical) {
        listed.sort(([x], [y]) => compareCodeUnits(x, y))
      } else if (listed.some(([name], at) => at > 0 && compareCodeUnits(listed[at - 1]?.[0] ?? '', name) > 0)) {
        fail(`${where}.alternatives`, 'are not in code-unit order')
      }
      const alternatives = new Map(
        listed.map(([name, alternative]) => {
          refuseSlash(name, `${where}.alternatives.${name}`)
          return [name, below(alternative, `${where}.${name}`)]
        }),
      )
      if (alternatives.size < 2) {
        fail(`${where}.alternatives`, 'names fewer than two')
      }
      return { type: 'union', alternatives }
    }
    case 'enum':
      return { type: 'enum', values: texts(spec['values'], `${where}.values`) }
    case 'map':
      return { type: 'map', values: below(spec['values'], `${where}.values`) }
    case 'list':
      return { type: 'list', items: below(spec['items'], `${where}.items`) }
    case 'object': {
      const properties = new Map(
        entries(spec['properties'], `${where}.properties`).map(
          ([name, property]) => [name, below(property, `${where}.${name}`)],
        ),
      )
      const required =
        spec['required'] === undefined
          ? []
          : texts(spec['required'], `${where}.required`)
      for (const name of required) {
        if (!properties.has(name)) {
          fail(`${where}.required`, `names no property ${name}`)
        }
      }
      return { type: 'object', properties, required }
    }
    default:
      return fail(where, 'has no value type')
  }
}

export function compileGraphSpec(json: unknown): GraphSpec {
  let source: string | undefined
  try {
    source = JSON.stringify(json)
  } catch (error) {
    if (error instanceof TypeError) {
      fail('root', 'is no JSON')
    }
    throw error
  }
  if (source === undefined) {
    fail('root', 'is no object')
  }
  const value: unknown = JSON.parse(source)
  if (nestsDeeperThan(value, GRAPH_MAX_DEPTH)) {
    fail('text', `nests deeper than ${GRAPH_MAX_DEPTH}`)
  }
  refuseCharacters(value)
  return compileParsed(value, source)
}

function refuseCharacters(value: unknown): void {
  const strings = textsOf(value)
  if (strings.some(text => /\p{Cs}/u.test(text))) {
    fail('text', 'has a lone surrogate')
  }
  for (const text of strings) {
    const broken = iJsonStringBreak(text)
    if (broken) {
      fail('text', broken)
    }
  }
}

function textsOf(value: unknown): string[] {
  const texts: string[] = []
  const pending: unknown[] = [value]
  while (pending.length > 0) {
    const next = pending.pop()
    if (typeof next === 'string') {
      texts.push(next)
    } else if (Array.isArray(next)) {
      for (const element of next.toReversed()) {
        pending.push(element)
      }
    } else if (isJson(next)) {
      for (const [key, member] of Object.entries(next).toReversed()) {
        pending.push(member, key)
      }
    }
  }
  return texts
}

function compileParsed(json: unknown, source: string): GraphSpec {
  const spec = object(json, 'root')
  const rawBlocks = list(spec['blocks'], 'blocks').map((entry, at): RawBlock => {
    const block = object(entry, `blocks[${at}]`)
    return {
      kind: text(block['kind'], `blocks[${at}].kind`),
      key: text(block['key'], `blocks[${at}].key`),
    }
  })
  const raw = list(spec['kinds'], 'kinds').map((kind, at) =>
    rawKind(kind, `kinds[${at}]`),
  )
  const { kinds, kindIndex } = compileKinds(raw, rawBlocks)
  const inputTypeMember = text(spec['inputTypeMember'], 'inputTypeMember')
  for (const kind of kinds) {
    if (
      kind.strings.some(field => field.name === inputTypeMember) ||
      kind.forms.some(form => form.allowed.has(inputTypeMember))
    ) {
      fail('inputTypeMember', `is a member of ${kind.name}`)
    }
  }
  const declarations = recordBlock(
    spec['declarations'],
    'declarations',
    GRAPH_DECLARATION_MEMBERS,
  )
  const chunks = recordBlock(spec['chunks'], 'chunks', GRAPH_CHUNK_MEMBERS)
  const overlays = recordBlock(spec['overlays'], 'overlays', GRAPH_OVERLAY_MEMBERS)
  const blockKeys = new Set(GRAPH_HEADER_MEMBERS)
  const placed: [string, string][] = [
    ...rawBlocks.map(({ key }, at): [string, string] => [`blocks[${at}].key`, key]),
    ['declarations.key', declarations.key],
    ['chunks.key', chunks.key],
    ['overlays.key', overlays.key],
  ]
  for (const [where, key] of placed) {
    if (blockKeys.has(key)) {
      fail(where, `repeats the key ${key}`)
    }
    blockKeys.add(key)
  }
  const kindNamed = (name: unknown, where: string) =>
    kindIndex.get(text(name, where)) ??
    fail(where, `names no kind ${String(name)}`)
  const column = (kind: number, field: string, where: string) => {
    const found =
      kinds[kind]?.strings.findIndex(string => string.name === field) ?? -1
    return found >= 0 ? found : fail(where, `names no string field ${field}`)
  }

  const nodeRules: GraphNodeRule[][] = kinds.map(() => [])
  for (const [at, entry] of list(spec['nodeRules'], 'nodeRules').entries()) {
    const where = `nodeRules[${at}]`
    const rule = object(entry, where)
    const kind = kindNamed(rule['kind'], `${where}.kind`)
    const slot = (name: string) =>
      role(kinds, kind, text(rule[name], `${where}.${name}`), where)
    const broken: GraphBreak = {
      rule: text(rule['rule'], `${where}.rule`),
      detail: text(rule['detail'], `${where}.detail`),
    }
    const builder = flag(rule['builder'], `${where}.builder`, true)
    const check = text(rule['check'], `${where}.check`)
    let test: GraphNodeTest
    switch (check) {
      case 'nonEmpty':
        test = { check, slot: slot('slot') }
        break
      case 'listedIn':
        test = { check, slot: slot('slot'), list: slot('list') }
        break
      case 'distinctBy':
      case 'distinctByUnlessAlike': {
        const of = slot('slot')
        test = {
          check,
          slot: of,
          field: column(targetOf(kinds, kind, of, where), text(rule['field'], `${where}.field`), where),
        }
        break
      }
      case 'functionalPairs': {
        const of = slot('slot')
        const pair = targetOf(kinds, kind, of, where)
        const from = role(kinds, pair, text(rule['from'], `${where}.from`), where)
        test = { check, slot: of, from, to: role(kinds, pair, text(rule['to'], `${where}.to`), where) }
        break
      }
      case 'twoOfOne': {
        const from = slot('from')
        const to = slot('to')
        test = {
          check,
          from,
          to,
          via: role(kinds, targetOf(kinds, kind, from, where), text(rule['via'], `${where}.via`), where),
        }
        break
      }
      default:
        return fail(where, `has no check ${check}`)
    }
    nodeRules[kind]?.push({ ...broken, builder, test, check: nodeCheck(kinds, test, broken) })
  }

  const walks = new Map<string, GraphWalk>()
  for (const [name, entry] of entries(spec['walks'], 'walks')) {
    const where = `walks.${name}`
    const walk = object(entry, where)
    const from = kindNamed(walk['from'], `${where}.from`)
    const roots = role(
      kinds,
      from,
      text(walk['roots'], `${where}.roots`),
      where,
    )
    const node = targetOf(kinds, from, roots, where)
    const rewrite =
      walk['rewrite'] === undefined
        ? undefined
        : object(walk['rewrite'], `${where}.rewrite`)
    const rewriteSlot =
      rewrite &&
      role(kinds, from, text(rewrite['slot'], `${where}.rewrite.slot`), where)
    const pair =
      rewriteSlot === undefined ? -1 : targetOf(kinds, from, rewriteSlot, where)
    const cross =
      walk['cross'] === undefined
        ? undefined
        : object(walk['cross'], `${where}.cross`)
    const into =
      cross && kindNamed(cross['into'], `${where}.cross.into`)
    const enter =
      cross &&
      into !== undefined &&
      role(kinds, into, text(cross['enter'], `${where}.cross.enter`), where)
    if (
      into !== undefined &&
      typeof enter === 'number' &&
      targetOf(kinds, into, enter, where) !== from
    ) {
      fail(`${where}.cross.enter`, `lists no ${kinds[from]?.name}`)
    }
    const walkFlag = (field: 'unresolved' | 'incomplete'): GraphWalkFlag | undefined => {
      if (walk[field] === undefined) {
        return undefined
      }
      const flag = text(walk[field], `${where}.${field}`)
      const of = (kind: number) => {
        const at = kinds[kind]?.flagNames.indexOf(flag) ?? -1
        return at < 0 ? undefined : at
      }
      const found = { node: of(node), from: of(from) }
      if (found.node === undefined && found.from === undefined) {
        fail(`${where}.${field}`, `names no flag of ${kinds[node]?.name} or ${kinds[from]?.name}`)
      }
      return found
    }
    const unresolved = walkFlag('unresolved')
    const incomplete = walkFlag('incomplete')
    walks.set(name, {
      name,
      from,
      roots,
      step: slotTo(kinds, node, walk['step'], node, `${where}.step`),
      node,
      rewrite:
        rewrite && rewriteSlot !== undefined
          ? {
              slot: rewriteSlot,
              from: slotTo(
                kinds,
                pair,
                rewrite['from'],
                node,
                `${where}.rewrite.from`,
              ),
              to: slotTo(
                kinds,
                pair,
                rewrite['to'],
                node,
                `${where}.rewrite.to`,
              ),
            }
          : undefined,
      cross:
        cross && into !== undefined && typeof enter === 'number'
          ? {
              via: leadsTo(
                kinds,
                node,
                role(
                  kinds,
                  node,
                  text(cross['via'], `${where}.cross.via`),
                  where,
                ),
                into,
                `${where}.cross.via`,
              ),
              into,
              enter,
              match: column(
                from,
                text(cross['match'], `${where}.cross.match`),
                `${where}.cross.match`,
              ),
            }
          : undefined,
      unresolved,
      incomplete,
    })
  }
  const walkNamed = (name: unknown, where: string) =>
    walks.get(text(name, where)) ?? fail(where, `names no walk ${String(name)}`)

  const subjects = new Map<string, GraphSubject>()
  for (const [name, entry] of entries(spec['subjects'], 'subjects')) {
    const where = `subjects.${name}`
    const levels: GraphSubjectLevel[] = []
    const keys: string[] = []
    let kind = -1
    for (const [at, value] of list(entry, where).entries()) {
      const level = object(value, `${where}[${at}]`)
      const here = `${where}[${at}]`
      if (level['block'] !== undefined) {
        kind = kindNamed(level['block'], here)
        levels.push({ type: 'block', kind })
        keys.push(`block:${kind}`)
      } else if (level['slot'] !== undefined) {
        const slot = role(kinds, kind, text(level['slot'], here), here)
        keys.push(`slot:${kind}:${slot}`)
        kind = targetOf(kinds, kind, slot, here)
        levels.push({ type: 'slot', slot, kind })
      } else if (level['walk'] !== undefined) {
        const walk = walkNamed(level['walk'], here)
        if (walk.from !== kind) {
          fail(here, `walks from no ${kinds[kind]?.name}`)
        }
        kind = walk.node
        levels.push({ type: 'walk', walk, kind })
        keys.push(`walk:${walk.name}`)
      } else if (level['union'] !== undefined) {
        const parts = list(level['union'], here).map((part, index) => {
          const spec = object(part, `${here}.union[${index}]`)
          const walk = walkNamed(spec['walk'], `${here}.union[${index}].walk`)
          const startsAt = (start: number | undefined) => {
            if (start !== walk.from) {
              fail(
                `${here}.union[${index}]`,
                `walks from no ${kinds[start ?? -1]?.name}`,
              )
            }
          }
          if (spec['level'] !== undefined) {
            const of = spec['level']
            if (typeof of !== 'number' || of !== at - 2) {
              fail(here, "unions a walk of no level but its parent's parent")
            }
            startsAt(levels[of]?.kind)
            return { level: of, walk }
          }
          const each = role(
            kinds,
            kind,
            text(spec['each'], `${here}.each`),
            here,
          )
          startsAt(targetOf(kinds, kind, each, here))
          return { each, walk }
        })
        kind = parts[0]?.walk.node ?? fail(here, 'unions nothing')
        if (parts.some(part => part.walk.node !== kind)) {
          fail(here, 'unions walks of more than one kind')
        }
        levels.push({ type: 'union', parts, kind })
        keys.push(`union:${at}:${name}`)
      } else if (level['reach'] !== undefined) {
        const reach = object(level['reach'], `${here}.reach`)
        const collected = paths(reach['collect'], `${here}.collect`)
        const { tries: roots, end: reachedKind } = rooted(
          kinds,
          kind,
          paths(reach['roots'], `${here}.roots`),
          `${here}.roots`,
        )
        const fromReached = collected
          .filter(path => path[0] === 'reached')
          .map(path => path.slice(1))
        const [via] = fromReached
        if (fromReached.length !== 1 || via?.length !== 1) {
          fail(here, 'collects no one slot of what it reaches')
        }
        const reachKind = kindNamed(reach['kind'], `${here}.kind`)
        const own = collected.filter(path => path[0] !== 'reached')
        levels.push({
          type: 'reach',
          roots,
          step: slotTo(
            kinds,
            reachedKind,
            reach['step'],
            reachedKind,
            `${here}.step`,
          ),
          collect: own.length
            ? rooted(kinds, kind, own, `${here}.collect`, reachKind).tries
            : [],
          reached: leadsTo(
            kinds,
            reachedKind,
            role(kinds, reachedKind, via?.[0] ?? '', here),
            reachKind,
            `${here}.collect`,
          ),
          kind: reachKind,
        })
        kind = reachKind
        keys.push(`reach:${at}:${name}`)
      } else {
        fail(here, 'is no level')
      }
    }
    subjects.set(name, {
      name,
      levels,
      kinds: levels.map(level => kinds[level.kind]?.name ?? ''),
      keys,
    })
  }

  const lifts =
    spec['lifts'] === undefined
      ? []
      : list(spec['lifts'], 'lifts').map((entry, at) =>
          compileLift(kinds, subjects, object(entry, `lifts[${at}]`), `lifts[${at}]`),
        )
  checkLiftChains(subjects, lifts)

  const compileDomain = (entry: unknown): GraphDomain => {
    const domain = object(entry, 'domain')
    const walk = walkNamed(domain['walk'], 'domain.walk')
    const packageKind = kindNamed(domain['package'], 'domain.package')
    const dependencies = object(domain['dependencies'], 'domain.dependencies')
    const kind = kindNamed(dependencies['kind'], 'domain.dependencies.kind')
    if (kind !== walk.node) {
      fail('domain.dependencies.kind', `is not the node kind of walk ${walk.name}`)
    }
    const where = 'domain.dependencies.slot'
    const slot = leadsTo(kinds, kind, role(kinds, kind, text(dependencies['slot'], where), where), packageKind, where)
    const uses = domain['uses'] === undefined ? undefined : subjectNamed(subjects, domain['uses'], 'domain.uses')
    const last = uses?.levels.at(-1)
    if (uses && (last?.type !== 'walk' || last.walk.name !== walk.name)) {
      fail('domain.uses', `ends in no walk ${walk.name}`)
    }
    const unreached =
      domain['unreached'] === undefined ? undefined : walkNamed(domain['unreached'], 'domain.unreached')
    if (unreached && unreached.node !== kind) {
      fail('domain.unreached', `is not a walk over ${kinds[kind]?.name}`)
    }
    const workspace =
      domain['workspace'] === undefined ? undefined : subjectNamed(subjects, domain['workspace'], 'domain.workspace')
    const reads = domain['reads'] === undefined ? undefined : subjectNamed(subjects, domain['reads'], 'domain.reads')
    if (reads && reads.levels.at(-1)?.kind !== kind) {
      fail('domain.reads', `ends in no ${kinds[kind]?.name}`)
    }
    if (workspace && reads && (workspace === reads || !shortestChains(reads.name, lifts.filter(lift => lift.form === 'end')).has(workspace.name))) {
      fail('domain.reads', `lies below no ${workspace.name}`)
    }
    return {
      walk: walk.name,
      package: packageKind,
      dependencies: { kind, slot },
      ...(uses ? { uses: uses.name } : {}),
      ...(unreached ? { unreached: unreached.name } : {}),
      ...(workspace ? { workspace: workspace.name } : {}),
      ...(reads ? { reads: reads.name } : {}),
    }
  }
  const domain = spec['domain'] === undefined ? undefined : compileDomain(spec['domain'])

  const compileReachedWithin = (): GraphReachedWithin => {
    const within = object(spec['reachedWithin'], 'reachedWithin')
    const scope = kindNamed(within['scope'], 'reachedWithin.scope')
    const withinSlot = role(
      kinds,
      scope,
      text(within['within'], 'reachedWithin.within'),
      'reachedWithin',
    )
    const withinRoots = paths(within['roots'], 'reachedWithin.roots')
    const withinNode = object(within['node'], 'reachedWithin.node')
    const withinKind = kindNamed(withinNode['kind'], 'reachedWithin.node.kind')
    const withinSlotName = kinds[scope]?.roles[withinSlot]
    const listedPaths = withinRoots
      .filter(path => path[0] === withinSlotName)
      .map(path => path.slice(1))
    const ownPaths = withinRoots.filter(path => path[0] !== withinSlotName)
    const memberKind = targetOf(kinds, scope, withinSlot, 'reachedWithin')
    if (!withinRoots.length) {
      fail('reachedWithin.roots', 'is empty')
    }
    const rootsFrom = (from: number, of: readonly string[][]) =>
      of.length
        ? rooted(kinds, from, of, 'reachedWithin.roots', withinKind).tries
        : []
    const form = formNamed(
      kinds,
      withinKind,
      withinNode['form'],
      'reachedWithin.node.form',
    )
    const target = role(
      kinds,
      withinKind,
      text(within['target'], 'reachedWithin.target'),
      'reachedWithin',
    )
    if (
      kinds[withinKind]?.forms[form]?.slots[target]?.targetKind !== memberKind
    ) {
      fail('reachedWithin.target', `leads to no ${kinds[memberKind]?.name}`)
    }
    return {
      rule: text(within['rule'], 'reachedWithin.rule'),
      scope,
      within: withinSlot,
      listed: rootsFrom(memberKind, listedPaths),
      own: rootsFrom(scope, ownPaths),
      step: slotTo(
        kinds,
        withinKind,
        within['step'],
        withinKind,
        'reachedWithin.step',
      ),
      kind: withinKind,
      form,
      target,
    }
  }
  const reachedWithin =
    spec['reachedWithin'] === undefined ? undefined : compileReachedWithin()

  const roots = kindNamed(spec['roots'], 'roots')
  const compileNumbering = (): GraphNumbering => {
    const numbered = object(spec['numbering'], 'numbering')
    const numberingKindIndex = kindNamed(numbered['kind'], 'numbering.kind')
    return {
      rule: text(numbered['rule'], 'numbering.rule'),
      kind: numberingKindIndex,
      step: slotTo(
        kinds,
        numberingKindIndex,
        numbered['step'],
        numberingKindIndex,
        'numbering.step',
      ),
      roots: rooted(
        kinds,
        roots,
        paths(numbered['roots'], 'numbering.roots'),
        'numbering.roots',
        numberingKindIndex,
      ).tries,
    }
  }
  const numbering =
    spec['numbering'] === undefined ? undefined : compileNumbering()

  const compileRebinding = (): GraphRebinding => {
    const rebound = object(spec['rebinding'], 'rebinding')
    const match = new Map<number, GraphMatch>()
    for (const [name, entry] of entries(rebound['match'], 'rebinding.match')) {
      const kind = kindNamed(name, `rebinding.match.${name}`)
      const rule = object(entry, `rebinding.match.${name}`)
      if (rule['position'] === true) {
        match.set(kind, { position: true })
        continue
      }
      const via =
        rule['via'] === undefined
          ? undefined
          : role(kinds, kind, text(rule['via'], 'via'), name)
      const of = via === undefined ? kind : targetOf(kinds, kind, via, name)
      match.set(kind, {
        identity: texts(rule['identity'], `rebinding.match.${name}.identity`).map(
          field => column(of, field, name),
        ),
        via,
      })
    }
    const readings = object(rebound['readings'], 'rebinding.readings')
    const viaRole = text(readings['via'], 'rebinding.readings.via')
    const via = new Map<number, number>()
    const prefixes = new Set<number>()
    const read = (walk: GraphWalk) => {
      if (!via.has(walk.node)) {
        via.set(walk.node, role(kinds, walk.node, viaRole, 'rebinding'))
      }
    }
    for (const { levels } of subjects.values()) {
      for (const level of levels) {
        if (level.type === 'block' || level.type === 'slot') {
          prefixes.add(level.kind)
        } else if (level.type === 'walk') {
          read(level.walk)
        } else if (level.type === 'union') {
          for (const part of level.parts) {
            read(part.walk)
            if ('each' in part) {
              prefixes.add(part.walk.from)
            }
          }
        }
      }
    }
    return { match, via, prefixes }
  }
  const rebinding =
    spec['rebinding'] === undefined ? undefined : compileRebinding()

  const extensions = list(spec['extensions'], 'extensions').map(
    (entry, at): GraphExtensionUse => {
      const where = `extensions[${at}]`
      const use = object(entry, where)
      return {
        name: text(use['name'], `${where}.name`),
        rule: text(use['rule'], `${where}.rule`),
        params: new Map(
          entries(use['params'], `${where}.params`).map(([name, value]) => [
            name,
            Array.isArray(value)
              ? texts(value, `${where}.params.${name}`)
              : text(value, `${where}.params.${name}`),
          ]),
        ),
      }
    },
  )

  return {
    name: text(spec['name'], 'name'),
    version:
      typeof spec['version'] === 'number' && Number.isFinite(spec['version'])
        ? spec['version']
        : fail('version', 'is no number'),
    inputTypeMember,
    rules: ruleNames(spec['rules']),
    kinds,
    kindIndex,
    blocks: rawBlocks.map(({ kind }, at) => {
      const index = kindNamed(kind, `blocks[${at}].kind`)
      return rawBlocks.findIndex(other => other.kind === kind) === at
        ? index
        : fail(`blocks[${at}].kind`, `repeats ${kind}`)
    }),
    declarations,
    chunks,
    overlays,
    roots,
    stringColumns: Math.max(0, ...kinds.map(kind => kind.strings.length)),
    nodeRules,
    cycles: edgeSet(kinds, kindIndex, spec['cycles'], 'through', 'cycles'),
    references: forwardEdges(
      kinds,
      edgeSet(kinds, kindIndex, spec['references'], 'forward', 'references'),
    ),
    reachedWithin,
    numbering,
    walks,
    subjects,
    lifts,
    domain,
    rebinding,
    extensions,
    source,
  }
}

const LIFT_FORMS: readonly GraphLiftForm[] = ['end', 'level', 'reach', 'name']

function subjectNamed(subjects: ReadonlyMap<string, GraphSubject>, name: unknown, at: string): GraphSubject {
  return subjects.get(text(name, at)) ?? fail(at, `names no subject kind ${String(name)}`)
}

function compileLift(
  kinds: readonly GraphKind[],
  subjects: ReadonlyMap<string, GraphSubject>,
  entry: Json,
  where: string,
): GraphLift {
  const from = subjectNamed(subjects, entry['from'], `${where}.from`)
  const to = subjectNamed(subjects, entry['to'], `${where}.to`)
  const form = LIFT_FORMS.find(each => each === entry['form']) ?? fail(`${where}.form`, 'is no lift form')
  const unfit = (): never => fail(where, `cannot lift ${from.name} to ${to.name} by ${form}`)
  const same = (x: readonly GraphSubjectLevel[], y: readonly GraphSubjectLevel[]) =>
    x.length === y.length && x.every((level, at) => levelKey(level) === levelKey(y[at]))
  const last = from.levels.at(-1)
  if (from === to) {
    return unfit()
  }
  if (form === 'end') {
    return same(from.levels.slice(0, -1), to.levels) ? { from: from.name, to: to.name, form } : unfit()
  }
  if (form === 'level') {
    const skipped = from.levels.at(-2)
    const union = to.levels.at(-1)
    const fits =
      last?.type === 'walk' &&
      skipped?.type === 'slot' &&
      union?.type === 'union' &&
      same(from.levels.slice(0, -2), to.levels.slice(0, -1)) &&
      union.parts.some(part => 'each' in part && part.each === skipped.slot && part.walk.name === last.walk.name)
    return fits ? { from: from.name, to: to.name, form } : unfit()
  }
  if (form === 'reach') {
    const reach = to.levels.at(-1)
    if (last?.type !== 'walk' || reach?.type !== 'reach' || to.levels.length !== 2 || levelKey(to.levels[0]) !== levelKey(from.levels[0])) {
      return unfit()
    }
    const inner = from.levels.slice(1, -1)
    const slots = inner.flatMap(level => (level.type === 'slot' ? [level.slot] : []))
    const { walk } = last
    const rooted =
      slots.length === inner.length &&
      reach.step === walk.step &&
      hasPath(reach.roots, [...slots, walk.roots]) &&
      (walk.rewrite === undefined || hasPath(reach.roots, [...slots, walk.rewrite.slot, walk.rewrite.to]))
    return rooted ? { from: from.name, to: to.name, form } : unfit()
  }
  const block = to.levels[0]
  const named = kinds[last?.kind ?? -1]
  if (to.levels.length !== 1 || block?.type !== 'block' || named === undefined) {
    return unfit()
  }
  const slots = named.roles.flatMap((_, slot) => (canLead(named, slot, block.kind) ? [slot] : []))
  const [slot] = slots
  return slots.length === 1 && slot !== undefined ? { from: from.name, to: to.name, form, slot } : unfit()
}

function levelKey(level: GraphSubjectLevel | undefined): string {
  switch (level?.type) {
    case 'walk':
      return JSON.stringify(['walk', level.walk.name])
    case 'union':
      return JSON.stringify([
        'union',
        level.parts.map(part => ('each' in part ? ['each', part.each] : ['level', part.level]).concat(part.walk.name)),
      ])
    case 'reach':
      return JSON.stringify(['reach', trieKey(level.roots), level.step, trieKey(level.collect), level.reached, level.kind])
    default:
      return JSON.stringify(level)
  }
}

// A reach lists what its paths reach in node order, so their order is no part of it.
function trieKey(tries: readonly GraphPathTrie[]): string {
  return JSON.stringify(
    tries.map(trie => [trie.slot, trie.leaf, trieKey(trie.below)]).sort(([x], [y]) => Number(x) - Number(y)),
  )
}

function hasPath(tries: readonly GraphPathTrie[], path: readonly number[]): boolean {
  let level = tries
  for (const [at, slot] of path.entries()) {
    const found = level.find(trie => trie.slot === slot)
    if (found === undefined) {
      return false
    }
    if (at === path.length - 1) {
      return found.leaf
    }
    level = found.below
  }
  return false
}

function checkLiftChains(subjects: ReadonlyMap<string, GraphSubject>, lifts: readonly GraphLift[]): void {
  const pairs = new Set<string>()
  for (const [at, { from, to }] of lifts.entries()) {
    const pair = JSON.stringify([from, to])
    if (pairs.has(pair)) {
      fail(`lifts[${at}]`, `lifts ${from} to ${to} again`)
    }
    pairs.add(pair)
  }
  const ends = lifts.filter(lift => lift.form === 'end')
  for (const from of subjects.keys()) {
    const byEnds = shortestChains(from, ends)
    for (const [to, count] of shortestChains(from, lifts)) {
      const chosen = byEnds.get(to) ?? count
      if (chosen > 1) {
        fail('lifts', `join ${from} to ${to} by ${chosen} shortest chains`)
      }
    }
  }
}

function shortestChains(from: string, lifts: readonly GraphLift[]): Map<string, number> {
  const chains = new Map<string, number>([[from, 1]])
  let frontier = [from]
  while (frontier.length > 0) {
    const next = new Map<string, number>()
    for (const kind of frontier) {
      for (const lift of lifts) {
        if (lift.from === kind && !chains.has(lift.to)) {
          next.set(lift.to, (next.get(lift.to) ?? 0) + (chains.get(kind) ?? 0))
        }
      }
    }
    for (const [kind, count] of next) {
      chains.set(kind, count)
    }
    frontier = [...next.keys()]
  }
  return chains
}

export type GraphNamedType = {
  readonly name: string
  readonly description: string | undefined
  readonly value: GraphValueType
}

export type GraphOverlaySet = {
  readonly types: readonly GraphNamedType[]
  readonly shared: readonly string[]
  readonly overlays: readonly GraphDeclaredOverlay[]
}

/** `subjects` are the subject kinds of the graph spec the set is for. */
export function compileOverlaySet(
  json: unknown,
  subjects: readonly string[],
): GraphOverlaySet {
  const set = object(json, 'overlay set')
  const typed = new Map(
    set['types'] === undefined ? [] : entries(set['types'], 'types'),
  )
  const shared =
    set['shared'] === undefined ? [] : texts(set['shared'], 'shared')
  for (const name of shared) {
    if (!typed.has(name)) {
      fail('shared', `names no type ${name}`)
    }
    refuseSlash(name, `shared ${name}`)
  }
  const declared: DeclaredTypes = { types: typed, shared: new Set(shared) }
  const types = [...typed].map(([name, value]): GraphNamedType => {
    const where = `type ${name}`
    const description = object(value, where)['description']
    return {
      name,
      description:
        description === undefined
          ? undefined
          : text(description, `${where}.description`),
      value: valueType(value, setResolver(declared, new Set([name])), where),
    }
  })
  const names = new Set<string>()
  const overlays = list(set['overlays'], 'overlays').map(
    (entry): GraphDeclaredOverlay => {
      const spec = object(entry, 'overlay')
      const name = text(spec['name'], 'overlay.name')
      const where = `overlay ${name}`
      if (names.has(name)) {
        fail(where, 'is named twice')
      }
      if (declared.shared.has(name)) {
        fail(where, 'is named as a shared type')
      }
      refuseSlash(name, where)
      names.add(name)
      if (spec['merge'] !== undefined && spec['merge'] !== 'agree') {
        fail(where, 'has no merge rule but agree')
      }
      const subject = text(spec['subject'], `${where}.subject`)
      if (!subjects.includes(subject)) {
        fail(where, `has no subject kind ${subject}`)
      }
      const value = valueType(
        spec['value'],
        setResolver(declared, new Set()),
        `${where}.value`,
      )
      const repeatable = flag(spec['repeatable'], `${where}.repeatable`, false)
      if (!repeatable && isGraphUnion(value)) {
        fail(`${where}.value`, 'is a union, which no record of its own holds')
      }
      return {
        name,
        subject,
        repeatable,
        value,
        merge: 'agree',
        written: flag(spec['written'], `${where}.written`, true),
      }
    },
  )
  return { types, shared, overlays }
}

/** Descriptions dropped. */
export type GraphTypeJson = {
  readonly json: unknown
  readonly named: ReadonlyMap<string, GraphNamedValueType>
}

export function graphTypeJson(type: GraphValueType): GraphTypeJson {
  const named = new Map<string, GraphNamedValueType>()
  const json = (at: GraphValueType): unknown => {
    switch (at.type) {
      case 'ref':
      case 'shared': {
        const known = named.get(at.name)
        if (known && !sameGraphValueType(known, at)) {
          throw new Error(`A type names two types ${at.name}`)
        }
        named.set(at.name, at)
        return { ref: at.name }
      }
      case 'enum':
        return { type: at.type, values: [...at.values] }
      case 'map':
        return { type: at.type, values: json(at.values) }
      case 'list':
        return { type: at.type, items: json(at.items) }
      case 'union':
        return {
          type: at.type,
          alternatives: Object.fromEntries(
            [...at.alternatives].map(([name, alternative]) => [name, json(alternative)]),
          ),
        }
      case 'object': {
        const required = [...new Set(at.required)].sort(compareCodeUnits)
        return {
          type: at.type,
          properties: Object.fromEntries(
            [...at.properties].map(([name, property]) => [name, json(property)]),
          ),
          ...(required.length ? { required } : {}),
        }
      }
      default:
        return { type: at.type }
    }
  }
  return { json: json(type), named }
}

export function compileGraphDeclaredType(
  json: unknown,
  use: (name: string) => GraphNamedValueType | undefined,
): GraphValueType {
  return valueType(
    json,
    (name, where) => use(name) ?? fail(where, `names no type ${name} it uses`),
    'value',
    true,
  )
}

export function isGraphUnion(type: GraphValueType): boolean {
  return type.type === 'union' || (type.type === 'ref' && isGraphUnion(type.value))
}

type GraphUnionType = Extract<GraphValueType, { type: 'union' }>

const alternativeChecks = new WeakMap<GraphUnionType, ((value: unknown) => boolean)[]>()

/** The first of a union's alternatives that accepts `value` (§8 Union), or -1. */
export function graphAlternativeOf(union: GraphUnionType, value: unknown): number {
  let checks = alternativeChecks.get(union)
  if (!checks) {
    checks = [...union.alternatives.values()].map(graphValueCheck)
    alternativeChecks.set(union, checks)
  }
  return checks.findIndex(check => check(value))
}

// Chunk names (§8) start with their owner's name and a `/`.
function refuseSlash(name: string, where: string): void {
  if (name.includes('/')) {
    fail(where, 'has a / in its name')
  }
}

export function graphOverlayType(
  set: GraphOverlaySet,
  name: string,
): GraphValueType {
  const overlay = set.overlays.find(candidate => candidate.name === name)
  if (!overlay) {
    throw new Error(`The overlay set has no overlay ${name}`)
  }
  return overlay.value
}

export function graphSharedType(
  set: GraphOverlaySet,
  name: string,
): GraphValueType {
  const type = set.shared.includes(name)
    ? set.types.find(candidate => candidate.name === name)
    : undefined
  if (!type) {
    throw new Error(`The overlay set has no shared type ${name}`)
  }
  return type.value
}

export function graphSharedCheck(
  set: GraphOverlaySet,
  name: string,
): (value: unknown) => boolean {
  return graphValueCheck(graphSharedType(set, name))
}

export function sameGraphValueType(
  x: GraphValueType,
  y: GraphValueType,
): boolean {
  switch (x.type) {
    case 'ref':
    case 'shared':
      return (
        y.type === x.type &&
        y.name === x.name &&
        sameGraphValueType(x.value, y.value)
      )
    case 'enum':
      return (
        y.type === 'enum' &&
        y.values.length === x.values.length &&
        x.values.every((value, at) => y.values[at] === value)
      )
    case 'map':
      return y.type === 'map' && sameGraphValueType(x.values, y.values)
    case 'list':
      return y.type === 'list' && sameGraphValueType(x.items, y.items)
    case 'union':
      return (
        y.type === 'union' &&
        y.alternatives.size === x.alternatives.size &&
        [...x.alternatives].every(([name, alternative], at) => {
          const other = [...y.alternatives][at]
          return other?.[0] === name && sameGraphValueType(alternative, other[1])
        })
      )
    case 'object':
      return (
        y.type === 'object' &&
        y.properties.size === x.properties.size &&
        y.required.length === x.required.length &&
        x.required.every(name => y.required.includes(name)) &&
        [...x.properties].every(([name, property]) => {
          const other = y.properties.get(name)
          return other !== undefined && sameGraphValueType(property, other)
        })
      )
    default:
      return y.type === x.type
  }
}

export function graphOverlayCheck(
  set: GraphOverlaySet,
  name: string,
): (value: unknown) => boolean {
  return graphValueCheck(graphOverlayType(set, name))
}

/** A member's type, and its step in a path (§8 Spot): empty for a map's. */
export function graphMemberType(
  type: Extract<GraphValueType, { type: 'map' | 'object' }>,
  key: string,
): { readonly type: GraphValueType; readonly step: string } | undefined {
  if (type.type === 'map') {
    return { type: type.values, step: '' }
  }
  const below = type.properties.get(key)
  return below && { type: below, step: key }
}

const structuredTypes = new WeakMap<GraphValueType, boolean>()

// Whether a value of the type may hold a list or a shared value.
export function graphValueStructured(type: GraphValueType): boolean {
  switch (type.type) {
    case 'list':
    case 'shared':
      return true
    case 'ref':
    case 'map':
    case 'object':
    case 'union':
      break
    default:
      return false
  }
  let found = structuredTypes.get(type)
  if (found === undefined) {
    found = holdsStructure(type)
    structuredTypes.set(type, found)
  }
  return found
}

function holdsStructure(type: GraphValueType): boolean {
  switch (type.type) {
    case 'ref':
      return graphValueStructured(type.value)
    case 'map':
      return graphValueStructured(type.values)
    case 'object':
      return [...type.properties.values()].some(graphValueStructured)
    case 'union':
      return [...type.alternatives.values()].some(graphValueStructured)
    default:
      return false
  }
}

export function isGraphHex(value: unknown): value is string {
  return typeof value === 'string' && value.length > 0 && value.length % 2 === 0 && /^[0-9a-f]*$/.test(value)
}

function checkCost(type: GraphValueType): number {
  switch (type.type) {
    case 'string':
    case 'natural':
    case 'true':
    case 'boolean':
    case 'enum':
      return 0
    case 'hex':
      return 1
    default:
      return 2
  }
}

export function graphValueCheck(
  type: GraphValueType,
): (value: unknown) => boolean {
  switch (type.type) {
    case 'ref':
    case 'shared':
      return graphValueCheck(type.value)
    case 'string':
      return value => typeof value === 'string'
    case 'hex':
      return isGraphHex
    case 'union': {
      // Any alternative accepting will do, so the cheapest are tried first.
      const checks = [...type.alternatives.values()]
        .sort((x, y) => checkCost(x) - checkCost(y))
        .map(graphValueCheck)
      return value => checks.some(check => check(value))
    }
    case 'natural':
      return value =>
        typeof value === 'number' && Number.isInteger(value) && value >= 0
    case 'true':
      return value => value === true
    case 'boolean':
      return value => typeof value === 'boolean'
    case 'enum': {
      const values: ReadonlySet<string> = new Set(type.values)
      return value => typeof value === 'string' && values.has(value)
    }
    case 'map': {
      const check = graphValueCheck(type.values)
      return value => isJson(value) && Object.values(value).every(check)
    }
    case 'list': {
      const check = graphValueCheck(type.items)
      return value => {
        if (!Array.isArray(value)) {
          return false
        }
        for (let at = 0; at < value.length; at++) {
          if (!(at in value) || !check(value[at])) {
            return false
          }
        }
        return true
      }
    }
    case 'json':
      return isJsonValue
    case 'object': {
      const checks = new Map(
        [...type.properties].map(([name, property]) => [
          name,
          graphValueCheck(property),
        ]),
      )
      const required: ReadonlySet<string> = new Set(type.required)
      return value => {
        if (!isJson(value)) {
          return false
        }
        let present = 0
        for (const key of Object.keys(value)) {
          const check = checks.get(key)
          const member = value[key]
          if (!check || (member !== undefined && !check(member))) {
            return false
          }
          if (member !== undefined && required.has(key)) {
            present++
          }
        }
        return present === required.size
      }
    }
  }
}

function ruleNames(value: unknown): GraphRuleNames {
  const rules = object(value, 'rules')
  const name = (rule: string) => text(rules[rule], `rules.${rule}`)
  return {
    header: name('header'),
    version: name('version'),
    record: name('record'),
    member: name('member'),
    target: name('target'),
    form: name('form'),
    emptyList: name('emptyList'),
    lists: name('lists'),
    blocks: name('blocks'),
    shared: name('shared'),
    reachable: name('reachable'),
  }
}

export function distinctUnlessAlike(
  targets: Iterable<number>,
  nameOf: (target: number) => unknown,
  alike: (a: number, b: number) => boolean,
): boolean {
  const named = new Map<unknown, number>()
  for (const target of targets) {
    const name = nameOf(target)
    const first = named.get(name)
    if (first === undefined) {
      named.set(name, target)
    } else if (first !== target && !alike(first, target)) {
      return false
    }
  }
  return true
}

function nodeCheck(kinds: readonly GraphKind[], test: GraphNodeTest, broken: GraphBreak): GraphNodeRule['check'] {
  switch (test.check) {
    case 'nonEmpty':
      return (nodes, node) => (nodes.targetsOf(node, test.slot).length ? undefined : broken)
    case 'listedIn':
      return (nodes, node) => {
        const [one] = nodes.targetsOf(node, test.slot)
        if (one === undefined) {
          return broken
        }
        for (const listed of nodes.targetsOf(node, test.list)) {
          if (listed === one) {
            return undefined
          }
        }
        return broken
      }
    case 'distinctBy':
      return (nodes, node) => {
        const targets = nodes.targetsOf(node, test.slot)
        const seen = new Set<unknown>()
        for (const target of targets) {
          seen.add(nodes.stringOf(target, test.field))
        }
        return seen.size === targets.length ? undefined : broken
      }
    case 'distinctByUnlessAlike':
      return (nodes, node, alike) =>
        distinctUnlessAlike(
          nodes.targetsOf(node, test.slot),
          target => nodes.stringOf(target, test.field),
          (a, b) => alike === 'merge' && alikeRecords(nodes, kinds[nodes.kindOf(a)]?.strings.length ?? 0, a, b),
        )
          ? undefined
          : broken
    case 'functionalPairs':
      return (nodes, node) => {
        const pairs = nodes.targetsOf(node, test.slot)
        const froms = new Set<number | undefined>()
        const tos: (number | undefined)[] = []
        for (const entry of pairs) {
          froms.add(nodes.targetsOf(entry, test.from)[0])
          tos.push(nodes.targetsOf(entry, test.to)[0])
        }
        return froms.size === pairs.length && !tos.some(target => froms.has(target)) ? undefined : broken
      }
    case 'twoOfOne': {
      // Nodes of two kinds are two nodes, so the target alone tells its form.
      const through = (nodes: GraphNodeAccess, target: number | undefined) =>
        target === undefined ? undefined : nodes.targetsOf(target, test.via)[0]
      return (nodes, node) => {
        const [left] = nodes.targetsOf(node, test.from)
        const [right] = nodes.targetsOf(node, test.to)
        return left !== undefined && left !== right && through(nodes, left) === through(nodes, right)
          ? undefined
          : broken
      }
    }
  }
}

// §5's one rule, edges compared by target: records of one kind alike in
// form (which fixes the flags), identity strings and targets.
function alikeRecords(
  nodes: GraphNodeAccess,
  strings: number,
  a: number,
  b: number,
): boolean {
  const form = nodes.formOf(a)
  if (form.index !== nodes.formOf(b).index) {
    return false
  }
  for (let column = 0; column < strings; column++) {
    if (nodes.stringOf(a, column) !== nodes.stringOf(b, column)) {
      return false
    }
  }
  return form.slots.every((_, at) =>
    equalTargets(nodes.targetsOf(a, at), nodes.targetsOf(b, at)),
  )
}

export function equalTargets(a: GraphTargets, b: GraphTargets): boolean {
  if (a.length !== b.length) {
    return false
  }
  for (let at = 0; at < a.length; at++) {
    if (a[at] !== b[at]) {
      return false
    }
  }
  return true
}

/**
 * The form a record or input of `kind` has, by which of its discriminating
 * members it holds; undefined when it has none of its kind's forms.
 */
export function graphFormOf(
  kind: GraphKind,
  has: (member: string) => boolean,
  isTrue: (member: string) => boolean,
): GraphForm | undefined {
  const { forms, discriminators } = kind
  if (forms.length === 1) {
    return forms[0]
  }
  for (const form of forms) {
    if (
      form.required.every(member => has(member)) &&
      discriminators.every(member => !has(member) || form.allowed.has(member))
    ) {
      return kind.flagNames.every((name, at) => !form.flags[at] || isTrue(name))
        ? form
        : undefined
    }
  }
  return undefined
}

/** Why a record or input of `kind` has none of its forms. */
export function graphFormFailure(
  kind: GraphKind,
  has: (member: string) => boolean,
  isTrue: (member: string) => boolean,
): string {
  const isFlag = (member: string) => kind.flagNames.includes(member)
  const variants = [
    ...new Set(
      kind.forms.flatMap(form =>
        form.required.filter(member => !isFlag(member)),
      ),
    ),
  ]
  if (variants.length && variants.filter(has).length !== 1) {
    return `names exactly one of ${variants.join(' and ')}`
  }
  const set = kind.flagNames.filter(has)
  const untrue = set.find(name => !isTrue(name))
  if (untrue !== undefined) {
    return `has ${untrue} other than true`
  }
  const sets = (form: GraphForm) =>
    kind.flagNames.filter((_, at) => form.flags[at])
  const form = kind.forms
    .filter(candidate => set.every(name => sets(candidate).includes(name)))
    .sort((a, b) => sets(a).length - sets(b).length)[0]
  if (!form || !set.length) {
    return 'has none of its forms'
  }
  const missing = sets(form).filter(name => !set.includes(name))
  if (missing.length) {
    return `is ${set.join(' and ')} only when ${missing.join(' and ')} too`
  }
  const others = kind.discriminators.filter(
    member =>
      !form.allowed.has(member) && !variants.includes(member) && !isFlag(member),
  )
  const slots = form.required.filter(member => !isFlag(member))
  const without = others.length ? ` with no ${others.join(' or ')}` : ''
  return `is ${set.join(' and ')} only as a ${slots.join(' and ')} ${kind.name}${without}`
}

export function graphKindSlot(
  spec: GraphSpec,
  kind: string,
  slot: string,
): number {
  const index = spec.kindIndex.get(kind)
  const found =
    index === undefined ? -1 : (spec.kinds[index]?.roles.indexOf(slot) ?? -1)
  if (found < 0) {
    throw new Error(`${kind} has no ${slot}`)
  }
  return found
}

