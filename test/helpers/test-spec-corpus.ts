import { readFileSync } from 'node:fs'

import { GraphSpecError, compileGraphSpec } from '../../src/graph/graph-spec.js'

import type { GraphSpec } from '../../src/graph/graph-spec.js'

export type SpecEdit =
  | { readonly path: readonly (string | number)[]; readonly value: unknown }
  | { readonly path: readonly (string | number)[]; readonly delete: true }

export type SpecOutcome = { readonly compiled: unknown } | { readonly refused: string }

export type SpecCase = {
  readonly name: string
  // A spec file, from the repository's root.
  readonly base: string
  readonly edits: readonly SpecEdit[]
  readonly expected: SpecOutcome
}

const MICRO_SBOM = 'src/format/micro-sbom-spec.json'
const ATLAS = 'test/helpers/test-atlas-spec.json'

export function specBase(base: string): unknown {
  return JSON.parse(readFileSync(new URL(`../../${base}`, import.meta.url), 'utf8'))
}

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

export function child(parent: unknown, key: string | number): unknown {
  if (Array.isArray(parent) && typeof key === 'number') {
    return parent[key]
  }
  return isRecord(parent) ? parent[String(key)] : undefined
}

/**
 * `base` with `edits` applied in turn; a member set anew goes last, and `-`
 * appends to a list.
 */
export function editedSpec(base: unknown, edits: readonly SpecEdit[]): unknown {
  let json = structuredClone(base)
  for (const edit of edits) {
    const key = edit.path.at(-1)
    if (key === undefined) {
      json = 'value' in edit ? structuredClone(edit.value) : undefined
      continue
    }
    const parent = edit.path.slice(0, -1).reduce(present, json)
    if ('delete' in edit) {
      if (!isRecord(parent) || !Object.hasOwn(parent, key)) {
        throw new Error(`No member to delete at ${edit.path.join('.')}`)
      }
      Reflect.deleteProperty(parent, String(key))
    } else if (Array.isArray(parent)) {
      if (key === '-') {
        parent.push(structuredClone(edit.value))
      } else if (typeof key === 'number' && key < parent.length) {
        parent[key] = structuredClone(edit.value)
      } else {
        throw new Error(`No element at ${edit.path.join('.')}`)
      }
    } else if (isRecord(parent)) {
      parent[String(key)] = structuredClone(edit.value)
    } else {
      throw new Error(`Nothing to edit at ${edit.path.join('.')}`)
    }
  }
  return json
}

function present(parent: unknown, key: string | number): unknown {
  const found = child(parent, key)
  if (found === undefined) {
    throw new Error(`No ${String(key)} to edit within`)
  }
  return found
}

export function engineDescription(spec: GraphSpec): unknown {
  return JSON.parse(spec.native.compiled())
}

/** What `compileGraphSpec` makes of a spec: the engine's description of it, or its refusal. */
export function specOutcome(json: unknown): SpecOutcome {
  try {
    return { compiled: engineDescription(compileGraphSpec(json)) }
  } catch (error) {
    if (error instanceof GraphSpecError) {
      return { refused: error.message }
    }
    throw error
  }
}

function at(path: string): (string | number)[] {
  return path === '' ? [] : path.split('.').map(step => (/^\d+$/.test(step) ? Number(step) : step))
}

function set(path: string, value: unknown): SpecEdit {
  return { path: at(path), value }
}

function drop(path: string): SpecEdit {
  return { path: at(path), delete: true }
}

type Authored = readonly [name: string, base: string, edits: readonly SpecEdit[], refused?: string]

const WALK_ROOTS = [
  ['regions', 'routes', 'starts'],
  ['regions', 'routes', 'detours', 'take'],
]

const reachOver = (roots: readonly (readonly string[])[], step: string) => [
  { block: 'map' },
  { reach: { roots, step, collect: [['reached', 'at']], kind: 'place' } },
]

const atlasReaching = (step: string): SpecEdit[] => [
  set('kinds.1.slots.-', { role: 'shortcut', arity: 'set', target: 'stop' }),
  set('kinds.1.keys.shortcut', 'h'),
  set('subjects.mapPlace', reachOver(WALK_ROOTS, step)),
  set('lifts', [{ from: 'leg', to: 'mapPlace', form: 'reach' }]),
]

const microSBOMLifting = (from: string, to: string, form: string): SpecEdit[] => [set('lifts', [{ from, to, form }])]

const DEPENDS_ON = { kind: 'dependency', slot: 'dependsOn' }

const ACCEPTED: readonly Authored[] = [
  ['micro-sbom', MICRO_SBOM, []],
  ['atlas', ATLAS, []],
  ['a domain with none of the fields only some operators read', MICRO_SBOM, [
    drop('domain.uses'), drop('domain.unreached'), drop('domain.workspace'), drop('domain.reads'),
  ]],
  ['no lifts', MICRO_SBOM, [drop('lifts'), drop('domain.workspace'), drop('domain.reads')]],
  ['a reach lift over the walk', ATLAS, atlasReaching('next')],
  ['a lift across a union level the two kinds share', MICRO_SBOM, [
    set('subjects.dependencyNext', [
      { block: 'producer' }, { slot: 'workspaces' }, { slot: 'members' },
      { union: [{ each: 'dependencyGroups', walk: 'group' }, { level: 1, walk: 'unreached' }] },
      { slot: 'dependsOn' },
    ]),
    set('lifts.-', { from: 'dependencyNext', to: 'memberDependency', form: 'end' }),
  ]],
  ['a lift across a reach level listing its paths in another order', ATLAS, [
    set('subjects.reachedRegion', [
      { block: 'map' },
      { reach: { roots: WALK_ROOTS, step: 'next', collect: [['reached', 'at']], kind: 'region' } },
    ]),
    set('subjects.reachedRoute', [
      { block: 'map' },
      { reach: { roots: [...WALK_ROOTS].reverse(), step: 'next', collect: [['reached', 'at']], kind: 'region' } },
      { slot: 'routes' },
    ]),
    set('lifts', [{ from: 'reachedRoute', to: 'reachedRegion', form: 'end' }]),
  ]],
  ['one forward edge per form', MICRO_SBOM, [
    set('references.forward', [{ ...DEPENDS_ON, form: 'module' }, { ...DEPENDS_ON, form: 'package' }]),
  ]],
  ['a distinctBy rule over a host-given name', ATLAS, [
    set('kinds.1.identity.-', { name: 'name', type: 'string', optional: true, host: true }),
    set('kinds.1.keys.name', 'a'),
    set('nodeRules.-', {
      rule: 'A14', check: 'distinctBy', kind: 'stop', slot: 'next', field: 'name', detail: 'two next stops share a name',
    }),
  ]],
  ['an edge within a cycle of kinds', ATLAS, [
    set('kinds.4.slots.-', { role: 'near', arity: 'set', target: 'region' }),
    set('kinds.4.keys.near', 'a'),
    set('cycles.through.-', { kind: 'region', slot: 'near' }),
    set('references.forward.-', { kind: 'region', slot: 'near', within: 'cycle' }),
  ]],
  ['a group label', MICRO_SBOM, [
    set('kinds.3.identity.-', { name: 'label', type: 'string', optional: true }),
    set('kinds.3.keys.label', 'l'),
  ]],
  ['subject kinds named by array indexes, which JavaScript lists first', ATLAS, [
    set('subjects.10', [{ block: 'place' }]),
    set('subjects.2', [{ block: 'map' }]),
    set('walks.0', { from: 'route', roots: 'starts', step: 'next' }),
  ]],
  ['a required flag on a slot of one', ATLAS, [set('kinds.1.slots.0.required', 'yes')]],
  ['a parse naming a slot twice', ATLAS, [set('kinds.1.forms.0.parse', ['next', 'at', 'next'])]],
  ['flags and absent slots named twice', MICRO_SBOM, [
    set('kinds.4.forms.3.flags', ['incomplete', 'unresolved', 'incomplete']),
    set('kinds.4.forms.3.absent', ['dependsOn', 'dependsOn']),
  ]],
  ['a fractional version', ATLAS, [set('version', 1.5)]],
  ['two root kinds', ATLAS, [set('roots', ['place', 'map'])]],
  ['numbering from two root kinds', MICRO_SBOM, [set('roots', ['workspace', 'producer']), set('numbering.roots.-', ['unreached'])]],
  ['numbering from a path one of two root kinds takes', ATLAS, [
    set('kinds.0.slots.-', { role: 'starts', arity: 'set', target: 'region' }),
    set('kinds.0.keys.starts', 's'),
    set('roots', ['place', 'route']),
    set('numbering', { rule: 'A13', kind: 'stop', step: 'next', roots: [['starts']] }),
  ]],
  ['numbering of a root kind, with no paths', ATLAS, [
    set('roots', ['stop', 'map']),
    set('numbering', { rule: 'A13', kind: 'stop', step: 'next', roots: [] }),
  ]],
  ['a slot no form renames, of a name objects inherit', ATLAS, [
    set('kinds.1.slots.-', { role: 'constructor', arity: 'set', target: 'stop' }),
    set('kinds.1.keys.constructor', 'c'),
  ]],
]

const REFUSED: readonly Authored[] = [
  ['a spec of no object', MICRO_SBOM, [set('', [])], 'Spec root: is no object'],
  ['no blocks', MICRO_SBOM, [drop('blocks')], 'Spec blocks: is no list'],
  ['a block of no object', MICRO_SBOM, [set('blocks.1', 'dependency')], 'Spec blocks[1]: is no object'],
  ['a block of no kind name', MICRO_SBOM, [set('blocks.1.kind', 5)], 'Spec blocks[1].kind: is no string'],
  ['a block of no key', MICRO_SBOM, [drop('blocks.1.key')], 'Spec blocks[1].key: is no string'],
  ['two kinds of one name', ATLAS, [set('kinds.-', { name: 'place', identity: [], slots: [], keys: {} })], 'Spec kind place: is named twice'],
  ['a block of no kind', MICRO_SBOM, [set('blocks.-', { kind: 'nothing', key: 'x' })], 'Spec blocks[7].kind: names no kind nothing'],
  ['a kind in two blocks', MICRO_SBOM, [set('blocks.-', { kind: 'package', key: 'x' })], 'Spec blocks[7].kind: repeats package'],
  ['no kinds', MICRO_SBOM, [drop('kinds')], 'Spec kinds: is no list'],
  ['a kind of no object', MICRO_SBOM, [set('kinds.2', 'member')], 'Spec kinds[2]: is no object'],
  ['a kind of no identity', MICRO_SBOM, [drop('kinds.0.identity')], 'Spec kinds[0].identity: is no list'],
  ['an identity field of no object', MICRO_SBOM, [set('kinds.0.identity.0', 'tool')], 'Spec kinds[0].identity[0]: is no object'],
  ['an identity field of no name', MICRO_SBOM, [set('kinds.0.identity.0.name', 1)], 'Spec kinds[0].identity[0].name: is no string'],
  ['an identity field of no type', MICRO_SBOM, [set('kinds.0.identity.0.type', 'text')], 'Spec kinds[0].tool: has no type of string or flag'],
  ['an optional of no boolean', MICRO_SBOM, [set('kinds.0.identity.1.optional', 'yes')], 'Spec kinds[0].source: is no boolean'],
  ['a host of no boolean', MICRO_SBOM, [set('kinds.6.identity.0.host', 1)], 'Spec kinds[6].id: is no boolean'],
  ['a kind of no slots', MICRO_SBOM, [drop('kinds.6.slots')], 'Spec kinds[6].slots: is no list'],
  ['a slot of no object', MICRO_SBOM, [set('kinds.0.slots.0', [])], 'Spec kinds[0].slots[0]: is no object'],
  ['a slot of no arity', MICRO_SBOM, [set('kinds.0.slots.0.arity', 'many')], 'Spec kinds[0].slots[0].arity: is no arity'],
  ['a slot of no role', MICRO_SBOM, [set('kinds.0.slots.0.role', null)], 'Spec kinds[0].slots[0].role: is no string'],
  ['a required of no boolean', MICRO_SBOM, [set('kinds.0.slots.0.required', 'true')], 'Spec kinds[0].slots[0].required: is no boolean'],
  ['a target of no string', MICRO_SBOM, [set('kinds.0.slots.0.target', 3)], 'Spec kinds[0].target: is no string'],
  ['forms of no list', MICRO_SBOM, [set('kinds.2.forms', {})], 'Spec kinds[2].forms: is no list'],
  ['a form of no object', MICRO_SBOM, [set('kinds.3.forms.0', 'resolved')], 'Spec kinds[3].forms[0]: is no object'],
  ['a kind of no name', MICRO_SBOM, [drop('kinds.6.name')], 'Spec kinds[6].name: is no string'],
  ['a default form of no string', MICRO_SBOM, [set('kinds.3.defaultForm', 0)], 'Spec kinds[3].defaultForm: is no string'],
  ['a form of no name', MICRO_SBOM, [set('kinds.3.forms.1.name', 2)], 'Spec kind dependencyGroup.forms[1].name: is no string'],
  ['members of no object', MICRO_SBOM, [set('kinds.4.forms.0.members', [])], 'Spec kind dependency.module.members: is no object'],
  ["a form's member", ATLAS, [set('kinds.1.forms.0.members.stop', { name: 'stop', target: 'stop' })], 'Spec kind stop.visit.members: names no slot stop'],
  ['a member of no object', MICRO_SBOM, [set('kinds.4.forms.0.members.subject', 'member')], 'Spec kind dependency.module.subject: is no object'],
  ['a member of no target', MICRO_SBOM, [drop('kinds.4.forms.0.members.subject.target')], 'Spec kind dependency.module.subject.target: is no string'],
  ['a member of no name', MICRO_SBOM, [drop('kinds.4.forms.0.members.subject.name')], 'Spec kind dependency.module.subject.name: is no string'],
  ['a slot of no target', MICRO_SBOM, [drop('kinds.4.forms.0.members')], 'Spec kind dependency.subject: has no target'],
  ['a target of no kind', MICRO_SBOM, [set('kinds.0.slots.0.target', 'workspaces')], 'Spec kind producer.workspaces: names no kind workspaces'],
  ['flags of no list', MICRO_SBOM, [set('kinds.3.forms.1.flags', 'unresolved')], 'Spec kind dependencyGroup.unresolved.flags: is no list'],
  ['a flag', MICRO_SBOM, [set('kinds.4.forms.2.flags', ['unresolvd'])], 'Spec kind dependency.unresolved.flags: names no flag unresolvd'],
  ['an absent slot', MICRO_SBOM, [set('kinds.4.forms.2.absent', ['dependsOnn'])], 'Spec kind dependency.unresolved.absent: names no slot dependsOnn'],
  ['a parsed slot', MICRO_SBOM, [set('kinds.4.forms.0.parse', ['dependsOn', 'subjects'])], 'Spec kind dependency.module.parse: names no slot subjects'],
  ['a kind in no block', MICRO_SBOM, [set('blocks', [
    { kind: 'dependency', key: 'd' }, { kind: 'replacement', key: 'r' }, { kind: 'dependencyGroup', key: 'g' },
    { kind: 'member', key: 'm' }, { kind: 'workspace', key: 'w' }, { kind: 'producer', key: 'p' },
  ])], 'Spec kind package: is in no block'],
  ['no default form', MICRO_SBOM, [set('kinds.3.defaultForm', 'resolvd')], 'Spec kind dependencyGroup: has no default form'],
  ['no input type member', MICRO_SBOM, [drop('inputTypeMember')], 'Spec inputTypeMember: is no string'],
  ['an inputTypeMember a string field also is', ATLAS, [set('inputTypeMember', 'label')], 'Spec inputTypeMember: is a member of route'],
  ['an inputTypeMember a slot also is', ATLAS, [set('inputTypeMember', 'next')], 'Spec inputTypeMember: is a member of stop'],
  ['an inputTypeMember a flag also is', ATLAS, [set('inputTypeMember', 'unmapped')], 'Spec inputTypeMember: is a member of stop'],
  ['a member of no key', MICRO_SBOM, [drop('kinds.4.keys.dependsOn')], 'Spec kind dependency.keys: gives dependsOn no key'],
  ['a key of no member', MICRO_SBOM, [set('kinds.6.keys.version', 'v')], 'Spec kind package.keys: names no member version'],
  ['a key twice in a record', MICRO_SBOM, [set('kinds.4.keys.dependsOn', 'p')], 'Spec kinds[4].keys.dependsOn: repeats the key p'],
  ['an empty key', MICRO_SBOM, [set('kinds.6.keys.id', '')], 'Spec kinds[6].keys.id: is empty'],
  ['a block key twice', MICRO_SBOM, [set('blocks.1.key', 'k')], 'Spec blocks[1].key: repeats the key k'],
  ['a block keyed spec', MICRO_SBOM, [set('blocks.0.key', 'spec')], 'Spec blocks[0].key: repeats the key spec'],
  ['a block keyed version', MICRO_SBOM, [set('chunks.key', 'version')], 'Spec chunks.key: repeats the key version'],
  ['an overlay block keyed as a node block', MICRO_SBOM, [set('overlays.key', 'p')], 'Spec overlays.key: repeats the key p'],
  ['a declaration member of no key', MICRO_SBOM, [drop('declarations.keys.uses')], 'Spec declarations.keys: gives uses no key'],
  ['a declaration key of no member', MICRO_SBOM, [set('declarations.keys.label', 'l')], 'Spec declarations.keys: names no member label'],
  ['a chunk member of no key', MICRO_SBOM, [drop('chunks.keys.declaration')], 'Spec chunks.keys: gives declaration no key'],
  ['a chunk key of no member', MICRO_SBOM, [set('chunks.keys.scope', 's')], 'Spec chunks.keys: names no member scope'],
  ['an overlay member of no key', MICRO_SBOM, [drop('overlays.keys.lengths')], 'Spec overlays.keys: gives lengths no key'],
  ['an overlay key of no member', MICRO_SBOM, [set('overlays.keys.kind', 'k')], 'Spec overlays.keys: names no member kind'],
  ['an overlay key twice', MICRO_SBOM, [set('overlays.keys.at', 'e')], 'Spec overlays.keys.entries: repeats the key e'],

  ['no node rules', MICRO_SBOM, [drop('nodeRules')], 'Spec nodeRules: is no list'],
  ['a node rule of no object', MICRO_SBOM, [set('nodeRules.0', null)], 'Spec nodeRules[0]: is no object'],
  ['a node rule of no kind', MICRO_SBOM, [set('nodeRules.0.kind', 'producers')], 'Spec nodeRules[0].kind: names no kind producers'],
  ['a node rule of no rule', MICRO_SBOM, [set('nodeRules.0.rule', 14)], 'Spec nodeRules[0].rule: is no string'],
  ['a node rule of no detail', MICRO_SBOM, [drop('nodeRules.0.detail')], 'Spec nodeRules[0].detail: is no string'],
  ['a builder of no boolean', MICRO_SBOM, [set('nodeRules.0.builder', 'no')], 'Spec nodeRules[0].builder: is no boolean'],
  ['a check it has not', MICRO_SBOM, [set('nodeRules.0.check', 'empty')], 'Spec nodeRules[0]: has no check empty'],
  ['no check', MICRO_SBOM, [drop('nodeRules.0.check')], 'Spec nodeRules[0].check: is no string'],
  ['a check of no string', MICRO_SBOM, [set('nodeRules.0.check', ['nonEmpty'])], 'Spec nodeRules[0].check: is no string'],
  ['a node rule of no slot name', MICRO_SBOM, [set('nodeRules.0.slot', 0)], 'Spec nodeRules[0].slot: is no string'],
  ['a node rule of no slot', MICRO_SBOM, [set('nodeRules.0.slot', 'workspace')], 'Spec nodeRules[0]: names no slot workspace of producer'],
  ['a list of no slot', MICRO_SBOM, [set('nodeRules.1.list', 'member')], 'Spec nodeRules[1]: names no slot member of workspace'],
  ['a distinct field of no name', MICRO_SBOM, [drop('nodeRules.2.field')], 'Spec nodeRules[2].field: is no string'],
  ['a distinct field of no column', MICRO_SBOM, [set('nodeRules.2.field', 'name')], 'Spec nodeRules[2]: names no string field name'],
  ['a distinct slot of two kinds', MICRO_SBOM, [set('nodeRules.2.kind', 'dependency'), set('nodeRules.2.slot', 'subject')], 'Spec nodeRules[2]: steps through subject of dependency to more than one kind'],
  ['a pair of no from', MICRO_SBOM, [set('nodeRules.3.from', 'source')], 'Spec nodeRules[3]: names no slot source of replacement'],
  ['a pair of no to', MICRO_SBOM, [set('nodeRules.3.to', 'target')], 'Spec nodeRules[3]: names no slot target of replacement'],
  ['two of one from no slot', MICRO_SBOM, [set('nodeRules.4.from', 'source')], 'Spec nodeRules[4]: names no slot source of replacement'],
  ['two of one via no slot', MICRO_SBOM, [set('nodeRules.4.via', 'package')], 'Spec nodeRules[4]: names no slot package of dependency'],
  ['an alike field of no column', MICRO_SBOM, [set('nodeRules.5.field', 'key')], 'Spec nodeRules[5]: names no string field key'],

  ['no walks', MICRO_SBOM, [drop('walks')], 'Spec walks: is no object'],
  ['a walk of no object', MICRO_SBOM, [set('walks.group', [])], 'Spec walks.group: is no object'],
  ['a walk from no kind', MICRO_SBOM, [set('walks.group.from', 'group')], 'Spec walks.group.from: names no kind group'],
  ['walk roots of no slot', MICRO_SBOM, [set('walks.group.roots', 'directs')], 'Spec walks.group: names no slot directs of dependencyGroup'],
  ['a rewrite of no object', MICRO_SBOM, [set('walks.group.rewrite', 'replacements')], 'Spec walks.group.rewrite: is no object'],
  ['a rewrite of no slot', MICRO_SBOM, [set('walks.group.rewrite.slot', 'replaced')], 'Spec walks.group: names no slot replaced of dependencyGroup'],
  ['a rewrite from no slot', MICRO_SBOM, [set('walks.group.rewrite.from', 'source')], 'Spec walks.group.rewrite.from: names no slot source of replacement'],
  ['a rewrite to two kinds', MICRO_SBOM, [set('walks.group.rewrite.slot', 'direct'), set('walks.group.rewrite.from', 'dependsOn'), set('walks.group.rewrite.to', 'subject')], 'Spec walks.group.rewrite.to: steps through subject of dependency to more than one kind'],
  ['an owner of no object', MICRO_SBOM, [set('walks.group.owner', true)], 'Spec walks.group.owner: is no object'],
  ['an owner of no kind', MICRO_SBOM, [set('walks.group.owner.kind', 'members')], 'Spec walks.group.owner.kind: names no kind members'],
  ['an owner of the walk\'s source kind', MICRO_SBOM, [set('walks.group.owner.kind', 'dependencyGroup')], 'Spec walks.group.owner.kind: names a kind the walk reads'],
  ['an owner of the walk\'s node kind', MICRO_SBOM, [set('walks.group.owner.kind', 'dependency')], 'Spec walks.group.owner.kind: names a kind the walk reads'],
  ['an owner of no sources slot', MICRO_SBOM, [set('walks.group.owner.sources', 'groups')], 'Spec walks.group.owner.sources: names no slot groups of member'],
  ['an owner listing no walk source', MICRO_SBOM, [set('walks.group.owner.sources', 'package')], 'Spec walks.group.owner.sources: leads to no dependencyGroup'],
  ['marks through no slot', MICRO_SBOM, [set('walks.group.marks', 'subjects')], 'Spec walks.group: names no slot subjects of dependency'],
  ['marks of no text', MICRO_SBOM, [set('walks.group.marks', 1)], 'Spec walks.group.marks: is no string'],
  ['a walk flag of no string', MICRO_SBOM, [set('walks.group.unresolved', true)], 'Spec walks.group.unresolved: is no string'],
  ['a walk flag', MICRO_SBOM, [set('walks.unreached.incomplete', 'missing')], 'Spec walks.unreached.incomplete: names no flag of dependency or workspace'],
  ['a walk step of no name', MICRO_SBOM, [drop('walks.group.step')], 'Spec walks.group.step: is no string'],
  ['a walk stepping to another kind', MICRO_SBOM, [set('walks.unreached.step', 'subject')], 'Spec walks.unreached.step: steps through subject of dependency to more than one kind'],
  ['a walk stepping away from its nodes', MICRO_SBOM, [
    set('walks.unreached', { from: 'workspace', roots: 'members', step: 'package' }),
  ], 'Spec walks.unreached.step: leads to no member'],

  ['no subjects', MICRO_SBOM, [drop('subjects')], 'Spec subjects: is no object'],
  ['a subject kind of no list', MICRO_SBOM, [set('subjects.producer', { block: 'producer' })], 'Spec subjects.producer: is no list'],
  ['a subject kind of no levels', ATLAS, [set('subjects.nowhere', [])], 'Spec subjects.nowhere: has no levels'],
  ['a level of no object', MICRO_SBOM, [set('subjects.producer.0', 'producer')], 'Spec subjects.producer[0]: is no object'],
  ['a level of nothing', MICRO_SBOM, [set('subjects.producer.0', {})], 'Spec subjects.producer[0]: is no level'],
  ['a subject block of no kind', MICRO_SBOM, [set('subjects.producer.0.block', 'producers')], 'Spec subjects.producer[0]: names no kind producers'],
  ['a slot level first', MICRO_SBOM, [set('subjects.package', [{ slot: 'id' }])], 'Spec subjects.package[0]: names no slot id of undefined'],
  ['a slot level of no slot', MICRO_SBOM, [set('subjects.workspace.1.slot', 'workspace')], 'Spec subjects.workspace[1]: names no slot workspace of producer'],
  ['a subject stepping to two kinds', MICRO_SBOM, [set('subjects.use.-', { slot: 'subject' })], 'Spec subjects.use[5]: steps through subject of dependency to more than one kind'],
  ['a walk level of no walk', MICRO_SBOM, [set('subjects.use.4.walk', 'groups')], 'Spec subjects.use[4]: names no walk groups'],
  ['a walk level from another kind', MICRO_SBOM, [set('subjects.member.-', { walk: 'group' })], 'Spec subjects.member[3]: walks from no member'],
  ['a union of nothing', MICRO_SBOM, [set('subjects.memberDependency.3.union', [])], 'Spec subjects.memberDependency[3]: unions nothing'],
  ['a union part of no object', MICRO_SBOM, [set('subjects.memberDependency.3.union.0', 'group')], 'Spec subjects.memberDependency[3].union[0]: is no object'],
  ['a union part of no walk', MICRO_SBOM, [set('subjects.memberDependency.3.union.0.walk', 'groups')], 'Spec subjects.memberDependency[3].union[0].walk: names no walk groups'],
  ['a union part of no each', MICRO_SBOM, [drop('subjects.memberDependency.3.union.0.each')], 'Spec subjects.memberDependency[3].each: is no string'],
  ['a union part each no slot', MICRO_SBOM, [set('subjects.memberDependency.3.union.0.each', 'groups')], 'Spec subjects.memberDependency[3]: names no slot groups of member'],
  ['a union part walking from what its slot lists not', MICRO_SBOM, [
    set('subjects.memberDependency.3', { union: [{ each: 'dependencyGroups', walk: 'unreached' }] }),
  ], 'Spec subjects.memberDependency[3].union[0]: walks from no dependencyGroup'],
  ['a union part walking from what its level holds not', MICRO_SBOM, [
    set('subjects.memberDependency.3', { union: [{ each: 'dependencyGroups', walk: 'group' }, { level: 1, walk: 'group' }] }),
  ], 'Spec subjects.memberDependency[3].union[1]: walks from no workspace'],
  ['a union of walks over two kinds', MICRO_SBOM, [
    set('kinds.2.slots.-', { role: 'next', arity: 'set', target: 'member' }),
    set('kinds.2.keys.next', 'n'),
    set('walks.members', { from: 'workspace', roots: 'members', step: 'next' }),
    set('subjects.memberDependency.3', { union: [{ each: 'dependencyGroups', walk: 'group' }, { level: 1, walk: 'members' }] }),
  ], 'Spec subjects.memberDependency[3]: unions walks of more than one kind'],
  ['a union part of another level', MICRO_SBOM, [set('subjects.memberDependency.3.union.1.level', 2)], "Spec subjects.memberDependency[3]: unions a walk of no level but its parent's parent"],
  ['a union part of a level named by a string', MICRO_SBOM, [set('subjects.memberDependency.3.union.1.level', '1')], "Spec subjects.memberDependency[3]: unions a walk of no level but its parent's parent"],
  ['a union part of a level above the first', MICRO_SBOM, [set('subjects.early', [{ union: [{ level: -2, walk: 'group' }] }])], 'Spec subjects.early[0].union[0]: walks from no undefined'],
  ['a reach of no object', MICRO_SBOM, [set('subjects.producerPackage.1.reach', [])], 'Spec subjects.producerPackage[1].reach: is no object'],
  ['a reach collecting no list', MICRO_SBOM, [drop('subjects.producerPackage.1.reach.collect')], 'Spec subjects.producerPackage[1].collect: is no list'],
  ['reach roots of none', MICRO_SBOM, [set('subjects.producerPackage.1.reach.roots', [])], 'Spec subjects.producerPackage[1].roots: is empty'],
  ['reach roots of an empty path', MICRO_SBOM, [set('subjects.producerPackage.1.reach.roots.-', [])], 'Spec subjects.producerPackage[1].roots: has an empty path'],
  ['reach roots ending at two kinds', MICRO_SBOM, [set('subjects.producerPackage.1.reach.roots.-', ['workspaces', 'members'])], 'Spec subjects.producerPackage[1].roots: end at more than one kind'],
  ['collecting two slots of what it reaches', MICRO_SBOM, [set('subjects.producerPackage.1.reach.collect.-', ['reached', 'dependsOn'])], 'Spec subjects.producerPackage[1]: collects no one slot of what it reaches'],
  ['collecting a path of what it reaches', MICRO_SBOM, [set('subjects.producerPackage.1.reach.collect.1', ['reached', 'subject', 'id'])], 'Spec subjects.producerPackage[1]: collects no one slot of what it reaches'],
  ['a reach of no kind', MICRO_SBOM, [set('subjects.producerPackage.1.reach.kind', 'packages')], 'Spec subjects.producerPackage[1].kind: names no kind packages'],
  ['a reach stepping to two kinds', MICRO_SBOM, [set('subjects.producerPackage.1.reach.step', 'subject')], 'Spec subjects.producerPackage[1].step: steps through subject of dependency to more than one kind'],
  ['collecting no package', MICRO_SBOM, [set('subjects.producerPackage.1.reach.collect.0', ['workspaces', 'members'])], 'Spec subjects.producerPackage[1].collect: end at no package'],
  ['collecting by no slot of what it reaches', MICRO_SBOM, [set('subjects.producerPackage.1.reach.collect.1', ['reached', 'subjects'])], 'Spec subjects.producerPackage[1]: names no slot subjects of dependency'],
  ['collecting no package from what it reaches', MICRO_SBOM, [set('subjects.producerPackage.1.reach.collect.1', ['reached', 'dependsOn'])], 'Spec subjects.producerPackage[1].collect: leads to no package'],

  ['lifts of no list', MICRO_SBOM, [set('lifts', {})], 'Spec lifts: is no list'],
  ['a lift of no object', MICRO_SBOM, [set('lifts.0', 'use')], 'Spec lifts[0]: is no object'],
  ['an end lift past one level', MICRO_SBOM, microSBOMLifting('use', 'member', 'end'), 'Spec lifts[0]: cannot lift use to member by end'],
  ['a level lift with no slot to skip', MICRO_SBOM, microSBOMLifting('group', 'member', 'level'), 'Spec lifts[0]: cannot lift group to member by level'],
  ['a reach lift to no reach', MICRO_SBOM, microSBOMLifting('use', 'group', 'reach'), 'Spec lifts[0]: cannot lift use to group by reach'],
  ['a name lift with no slot to name by', MICRO_SBOM, microSBOMLifting('group', 'package', 'name'), 'Spec lifts[0]: cannot lift group to package by name'],
  ['a lift to itself', MICRO_SBOM, microSBOMLifting('use', 'use', 'end'), 'Spec lifts[0]: cannot lift use to use by end'],
  ['a lift from no subject kind', MICRO_SBOM, microSBOMLifting('usage', 'group', 'end'), 'Spec lifts[0].from: names no subject kind usage'],
  ['a lift to no subject kind', MICRO_SBOM, microSBOMLifting('use', 'groups', 'end'), 'Spec lifts[0].to: names no subject kind groups'],
  ['a lift of no form', MICRO_SBOM, microSBOMLifting('use', 'group', 'up'), 'Spec lifts[0].form: is no lift form'],
  ['a reach by another step', ATLAS, atlasReaching('shortcut'), 'Spec lifts[0]: cannot lift leg to mapPlace by reach'],
  ['a reach missing a walk root', MICRO_SBOM, [
    set('subjects.producerPackage.1.reach.roots', [
      ['workspaces', 'unreached'],
      ['workspaces', 'members', 'dependencyGroups', 'replacements', 'from'],
      ['workspaces', 'members', 'dependencyGroups', 'replacements', 'to'],
    ]),
  ], 'Spec lifts[7]: cannot lift use to producerPackage by reach'],
  ['a lift declared twice', MICRO_SBOM, [set('lifts.-', { from: 'use', to: 'group', form: 'end' })], 'Spec lifts[11]: lifts use to group again'],
  ['two shortest chains between two kinds', ATLAS, [
    set('subjects.east', reachOver(WALK_ROOTS, 'next')),
    set('subjects.west', reachOver(WALK_ROOTS, 'next')),
    set('lifts', ['east', 'west'].flatMap(via => [
      { from: 'leg', to: via, form: 'reach' },
      { from: via, to: 'map', form: 'end' },
    ])),
  ], 'Spec lifts: join leg to map by 2 shortest chains'],

  ['a domain of no object', MICRO_SBOM, [set('domain', 'group')], 'Spec domain: is no object'],
  ['a domain over no walk', MICRO_SBOM, [set('domain.walk', 'groups')], 'Spec domain.walk: names no walk groups'],
  ['a domain over no package kind', MICRO_SBOM, [set('domain.package', 'packages')], 'Spec domain.package: names no kind packages'],
  ['a domain of no dependencies', MICRO_SBOM, [drop('domain.dependencies')], 'Spec domain.dependencies: is no object'],
  ['dependencies the walk does not visit', MICRO_SBOM, [set('domain.dependencies.kind', 'member')], 'Spec domain.dependencies.kind: is not the node kind of walk group'],
  ['dependencies naming by no slot', MICRO_SBOM, [set('domain.dependencies.slot', 'names')], 'Spec domain.dependencies.slot: names no slot names of dependency'],
  ['dependencies naming no package', MICRO_SBOM, [set('domain.dependencies.slot', 'dependsOn')], 'Spec domain.dependencies.slot: leads to no package'],
  ['uses of no subject kind', MICRO_SBOM, [set('domain.uses', 'usage')], 'Spec domain.uses: names no subject kind usage'],
  ['uses ending in no walk', MICRO_SBOM, [set('domain.uses', 'group')], 'Spec domain.uses: ends in no walk group'],
  ['unreached readings of no walk', MICRO_SBOM, [set('domain.unreached', 'unread')], 'Spec domain.unreached: names no walk unread'],
  ['unreached readings over another kind', MICRO_SBOM, [
    set('kinds.2.slots.-', { role: 'next', arity: 'set', target: 'member' }),
    set('kinds.2.keys.next', 'n'),
    set('walks.members', { from: 'workspace', roots: 'members', step: 'next' }),
    set('domain.unreached', 'members'),
  ], 'Spec domain.unreached: is not a walk over dependency'],
  ['reads ending in no dependency', MICRO_SBOM, [set('domain.reads', 'member')], 'Spec domain.reads: ends in no dependency'],
  ['reads below no workspace', MICRO_SBOM, [set('domain.workspace', 'group')], 'Spec domain.reads: lies below no group'],
  ['reads that are the workspaces themselves', MICRO_SBOM, [set('domain.workspace', 'memberDependency')], 'Spec domain.reads: lies below no memberDependency'],

  ['reached-within of no object', MICRO_SBOM, [set('reachedWithin', [])], 'Spec reachedWithin: is no object'],
  ['reached-within of no scope', MICRO_SBOM, [set('reachedWithin.scope', 'workspaces')], 'Spec reachedWithin.scope: names no kind workspaces'],
  ['reached-within within no slot', MICRO_SBOM, [set('reachedWithin.within', 'member')], 'Spec reachedWithin: names no slot member of workspace'],
  ['reached-within of no kind', MICRO_SBOM, [drop('reachedWithin.kind')], 'Spec reachedWithin.kind: is no string'],
  ['reached-within of no roots', MICRO_SBOM, [set('reachedWithin.roots', [])], 'Spec reachedWithin.roots: is empty'],
  ['reached roots of the members alone', MICRO_SBOM, [set('reachedWithin.roots.2', ['members'])], 'Spec reachedWithin.roots: has an empty path'],
  ['reached roots ending at no dependency', MICRO_SBOM, [set('reachedWithin.roots', [['members', 'package']])], 'Spec reachedWithin.roots: end at no dependency'],
  ['a reached node naming no member', MICRO_SBOM, [set('reachedWithin.target', 'dependsOn')], 'Spec reachedWithin.target: leads to no member'],
  ['reached-within of no rule', MICRO_SBOM, [drop('reachedWithin.rule')], 'Spec reachedWithin.rule: is no string'],
  ['reached-within stepping to two kinds', MICRO_SBOM, [set('reachedWithin.step', 'subject')], 'Spec reachedWithin.step: steps through subject of dependency to more than one kind'],

  ['roots of no list', MICRO_SBOM, [set('roots', 'producer')], 'Spec roots: is no list'],
  ['roots of none', MICRO_SBOM, [set('roots', [])], 'Spec roots: is empty'],
  ['roots of no kind', MICRO_SBOM, [set('roots', ['producers'])], 'Spec roots[0]: names no kind producers'],
  ['a root kind twice', MICRO_SBOM, [set('roots', ['producer', 'package', 'producer'])], 'Spec roots[2]: repeats producer'],
  ['numbering from no root', MICRO_SBOM, [set('roots', ['package', 'producer']), set('numbering.roots.-', ['members'])], 'Spec numbering.roots: names no slot members of producer or package'],
  ['numbering of no object', MICRO_SBOM, [set('numbering', true)], 'Spec numbering: is no object'],
  ['numbering of no kind', MICRO_SBOM, [set('numbering.kind', 'dependencies')], 'Spec numbering.kind: names no kind dependencies'],
  ['numbering with no roots', MICRO_SBOM, [set('numbering.roots', [])], 'Spec numbering.roots: is empty'],
  ['numbering roots ending at no dependency', MICRO_SBOM, [set('numbering.roots', [['workspaces', 'members']])], 'Spec numbering.roots: end at no dependency'],
  ['numbering stepping to two kinds', MICRO_SBOM, [set('numbering.step', 'subject')], 'Spec numbering.step: steps through subject of dependency to more than one kind'],

  ['rebinding of no object', MICRO_SBOM, [set('rebinding', 1)], 'Spec rebinding: is no object'],
  ['rebinding matching no kind', MICRO_SBOM, [set('rebinding.match.producers', { position: true })], 'Spec rebinding.match.producers: names no kind producers'],
  ['a match of no object', MICRO_SBOM, [set('rebinding.match.package', 'id')], 'Spec rebinding.match.package: is no object'],
  ['a match via no string', MICRO_SBOM, [set('rebinding.match.workspace.via', 1)], 'Spec via: is no string'],
  ['a match via no slot', MICRO_SBOM, [set('rebinding.match.workspace.via', 'roots')], 'Spec workspace: names no slot roots of workspace'],
  ['a match of no identity', MICRO_SBOM, [drop('rebinding.match.package.identity')], 'Spec rebinding.match.package.identity: is no list'],
  ['a match by no field', MICRO_SBOM, [set('rebinding.match.member.identity', ['name'])], 'Spec member: names no string field name'],
  ['a match by a position not true', MICRO_SBOM, [set('rebinding.match.dependencyGroup.position', 'yes')], 'Spec rebinding.match.dependencyGroup.identity: is no list'],
  ['rebinding of no readings', MICRO_SBOM, [drop('rebinding.readings')], 'Spec rebinding.readings: is no object'],
  ['readings via no slot', MICRO_SBOM, [set('rebinding.readings.via', 'origin')], 'Spec rebinding: names no slot origin of dependency'],

  ['no extensions', MICRO_SBOM, [drop('extensions')], 'Spec extensions: is no list'],
  ['an extension of no object', MICRO_SBOM, [set('extensions.0', 'lockfileForm')], 'Spec extensions[0]: is no object'],
  ['an extension of no name', MICRO_SBOM, [drop('extensions.0.name')], 'Spec extensions[0].name: is no string'],
  ['an extension of no rule', MICRO_SBOM, [drop('extensions.0.rule')], 'Spec extensions[0].rule: is no string'],
  ['extension params of no object', MICRO_SBOM, [set('extensions.0.params', [])], 'Spec extensions[0].params: is no object'],
  ['an extension param of no string', MICRO_SBOM, [set('extensions.0.params.scope', 1)], 'Spec extensions[0].params.scope: is no string'],
  ['an extension param listing no string', MICRO_SBOM, [set('extensions.0.params.labels.1', null)], 'Spec extensions[0].params.labels[1]: is no string'],

  ['no name', MICRO_SBOM, [drop('name')], 'Spec name: is no string'],
  ['a version of no number', MICRO_SBOM, [set('version', '1')], 'Spec version: is no number'],
  ['no rules', MICRO_SBOM, [drop('rules')], 'Spec rules: is no object'],
  ['a rule of no name', MICRO_SBOM, [drop('rules.reachable')], 'Spec rules.reachable: is no string'],

  ['no cycles', MICRO_SBOM, [drop('cycles')], 'Spec cycles: is no object'],
  ['cycles of no rule', MICRO_SBOM, [drop('cycles.rule')], 'Spec cycles.rule: is no string'],
  ['cycles through no list', MICRO_SBOM, [drop('cycles.through')], 'Spec cycles.through: is no list'],
  ['an edge of no object', MICRO_SBOM, [set('cycles.through.0', 'dependsOn')], 'Spec cycles.through[0]: is no object'],
  ['an edge of no kind', MICRO_SBOM, [set('cycles.through.0.kind', 'dependencies')], 'Spec cycles.through[0].kind: names no kind'],
  ['an edge of no slot', MICRO_SBOM, [set('cycles.through.0.slot', 'dependents')], 'Spec cycles.through[0]: names no slot dependents of dependency'],
  ["an edge's form", MICRO_SBOM, [set('cycles.through.1', { kind: 'dependency', slot: 'subject', form: 'modul' })], 'Spec cycles.through[1].form: names no form modul'],
  ['a within', MICRO_SBOM, [set('references.forward.0.within', 'cylce')], 'Spec references.forward[0].within: is no cycle'],
  ['an edge within a cycle of one form', MICRO_SBOM, [set('references.forward', [{ ...DEPENDS_ON, form: 'package', within: 'cycle' }])], 'Spec references.forward[0].form: limits an edge within a cycle to one form'],
  ['an edge listed twice', MICRO_SBOM, [set('references.forward', [{ ...DEPENDS_ON, within: 'cycle' }, DEPENDS_ON])], 'Spec references.forward[1]: overlaps references.forward[0]'],
  ['a forward edge to another kind', MICRO_SBOM, [set('references.forward.-', { kind: 'dependencyGroup', slot: 'direct' })], 'Spec references.forward[1]: is an edge to another kind'],
  ["an edge of every form after one of a form's", MICRO_SBOM, [set('references.forward', [{ ...DEPENDS_ON, form: 'module' }, DEPENDS_ON])], 'Spec references.forward[1]: overlaps references.forward[0]'],
]

/** Each case of `corpus/format/spec.jsonl`, checked against `compileGraphSpec`. */
export function specCorpus(): SpecCase[] {
  const names = new Set<string>()
  return [...ACCEPTED, ...REFUSED].map(([name, base, edits, refused]) => {
    if (names.has(name)) {
      throw new Error(`Spec case ${name} twice`)
    }
    names.add(name)
    const expected = specOutcome(editedSpec(specBase(base), edits))
    const outcome = 'refused' in expected ? `refused: ${expected.refused}` : 'compiled'
    if (outcome !== (refused === undefined ? 'compiled' : `refused: ${refused}`)) {
      throw new Error(`Spec case ${name}: ${outcome}`)
    }
    return { name, base, edits, expected }
  })
}

export function specCorpusText(cases: readonly SpecCase[]): string {
  return cases.map(entry => `${JSON.stringify(entry)}\n`).join('')
}
