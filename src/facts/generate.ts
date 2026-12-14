import { readFileSync } from 'node:fs'
import { isDeepStrictEqual } from 'node:util'

import { MICRO_SBOM_DECLARATIONS, MicroSBOMScope, MicroSBOMStatements } from './micro-sbom-facts.generated.js'
import { FactScope } from './query.js'
import { engine } from '../engine/engine.js'
import { GraphRecordError, engineError } from '../graph/graph-errors.js'
import { isJsonObject } from '../util/canonical-json.js'

import type { JsonValue as Json } from '../util/canonical-json.js'

type Member = 'word' | 'dependency' | 'group' | 'workspace'

// A union's sorts in the order a union numbers them.
type TermSort = Member | readonly Member[]

type Column = ({ readonly sort: TermSort } | { readonly value: number }) & { readonly role: string }

type Predicate = {
  readonly name: string
  readonly columns: readonly Column[]
  readonly stated: boolean
}

type Refs = 'writer' | 'spec'

/** What a generated module names: the file it is generated from. */
export type MicroSBOMModuleOptions = { readonly source: string }

const MEMBERS: readonly Member[] = ['word', 'dependency', 'group', 'workspace']

const SCALARS = new Set(['string', 'natural', 'true', 'null', 'boolean', 'json'])

const RESERVED = new Set(
  (
    'await break case catch class const continue debugger default delete do else enum export extends false finally for ' +
    'function if implements import in instanceof interface let new null package private protected public return static ' +
    'super switch this throw true try typeof var void while with yield subject'
  ).split(' '),
)

const STATEMENT_MEMBERS = new Set(['stated'])

function fail(message: string): never {
  throw new Error(message)
}

function members(value: unknown, place: string): ReadonlyMap<string, unknown> {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) {
    return fail(`${place} is no object`)
  }
  return new Map(Object.entries(value))
}

function list(value: unknown, place: string): readonly unknown[] {
  return Array.isArray(value) ? value : fail(`${place} is no list`)
}

function text(value: unknown, place: string): string {
  return typeof value === 'string' ? value : fail(`${place} is no string`)
}

function only(found: ReadonlyMap<string, unknown>, allowed: readonly string[], place: string): void {
  for (const key of found.keys()) {
    if (!allowed.includes(key)) {
      fail(`${place} has no member ${key}`)
    }
  }
}

function natural(value: unknown, place: string): number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 0 ? value : fail(`${place} is no natural number`)
}

/** A value type in the writer's form, each ref carrying the type it names. */
class Types {
  readonly #named: ReadonlyMap<string, unknown>
  readonly #refs: Refs
  readonly #holding: string[] = []

  constructor(named: ReadonlyMap<string, unknown>, refs: Refs) {
    this.#named = named
    this.#refs = refs
  }

  of(value: unknown, place: string): Json {
    const found = members(value, place)
    const reference = found.get('ref')
    if (this.#refs === 'spec' && reference !== undefined) {
      only(found, ['ref'], place)
      return this.#ref(text(reference, `${place}.ref`), undefined, place)
    }
    const kind = text(found.get('type'), `${place}.type`)
    if (SCALARS.has(kind)) {
      only(found, ['type'], place)
      return { type: kind }
    }
    switch (kind) {
      case 'hex': {
        only(found, ['type', 'bytes'], place)
        const bytes = found.get('bytes')
        return bytes === undefined ? { type: kind } : { type: kind, bytes: natural(bytes, `${place}.bytes`) }
      }
      case 'enum':
        only(found, ['type', 'values'], place)
        return { type: kind, values: list(found.get('values'), `${place}.values`).map((item, at) => text(item, `${place}.values.${at}`)) }
      case 'map':
      case 'list': {
        const inner = kind === 'map' ? 'values' : 'items'
        only(found, ['type', inner, 'minItems'], place)
        const minItems = found.get('minItems')
        const typed = { type: kind, [inner]: this.of(found.get(inner), `${place}.${inner}`) }
        return minItems === undefined ? typed : { ...typed, minItems: natural(minItems, `${place}.minItems`) }
      }
      case 'union':
        only(found, ['type', 'alternatives'], place)
        return { type: kind, alternatives: this.#members(found.get('alternatives'), `${place}.alternatives`) }
      case 'object': {
        only(found, ['type', 'properties', 'required'], place)
        const properties = this.#members(found.get('properties'), `${place}.properties`)
        const required = found.get('required')
        return required === undefined
          ? { type: kind, properties }
          : { type: kind, properties, required: list(required, `${place}.required`).map((item, at) => text(item, `${place}.required.${at}`)) }
      }
      case 'ref':
        if (this.#refs === 'writer') {
          only(found, ['type', 'name', 'value'], place)
          return this.#ref(text(found.get('name'), `${place}.name`), found.get('value'), place)
        }
        return fail(`${place} names a type as { ref }`)
      default:
        return fail(`${place} has no value type ${kind}`)
    }
  }

  #members(value: unknown, place: string): { readonly [name: string]: Json } {
    return Object.fromEntries([...members(value, place)].map(([name, member]) => [name, this.of(member, `${place}.${name}`)]))
  }

  #ref(name: string, given: unknown, place: string): Json {
    if (this.#holding.includes(name)) {
      return fail(`Type ${name} holds itself`)
    }
    const named = this.#named.get(name)
    const value = named ?? given
    if (value === undefined) {
      return fail(`${place} names no type ${name}`)
    }
    this.#holding.push(name)
    const typed = this.of(value, name)
    if (named !== undefined && given !== undefined && !isDeepStrictEqual(typed, this.of(given, `${place}.value`))) {
      fail(`${place} types ${name} unlike its declaration`)
    }
    this.#holding.pop()
    return { type: 'ref', name, value: typed }
  }
}

function memberOf(value: unknown, place: string): Member {
  return MEMBERS.find((known) => known === value) ?? fail(`${place} is no sort`)
}

function sortOf(value: unknown, place: string): TermSort {
  if (!Array.isArray(value)) {
    return memberOf(value, place)
  }
  const named = value.map((sort: unknown, at) => memberOf(sort, `${place}.${at}`))
  if (new Set(named).size !== named.length) {
    return fail(`${place} names a sort twice`)
  }
  if (named.length < 2) {
    return fail(`${place} is a union of fewer than two sorts`)
  }
  return MEMBERS.filter((member) => named.includes(member))
}

function single(sort: TermSort, place: string): Member {
  return typeof sort === 'string' ? sort : fail(`${place} is a union, not one sort`)
}

function sortType(sort: TermSort): string {
  return typeof sort === 'string' ? quoted(sort) : `FactUnion<${sort.map(quoted).join(' | ')}>`
}

function sortJson(value: unknown): Json {
  return Array.isArray(value) ? value.map((item) => String(item)) : String(value)
}

function termColumn(value: unknown, place: string): { readonly sort: TermSort; readonly role: string } {
  const sort = sortOf(value, place)
  const capital = (name: string) => `${name.charAt(0).toUpperCase()}${name.slice(1)}`
  return { sort, role: Array.isArray(value) ? value.map((name, at) => (at === 0 ? String(name) : capital(String(name)))).join('Or') : String(value) }
}

// A host column's default role is its sort's name, its sorts' joined by `Or`, or `value`; a repeat is numbered from 2.
function defaultRoles(columns: readonly Column[]): readonly Column[] {
  return columns.map((column, at) => {
    const before = columns.slice(0, at).filter((other) => other.role === column.role).length
    return before === 0 ? column : { ...column, role: `${column.role}${before + 1}` }
  })
}

function givenRoles(columns: readonly Column[], given: readonly string[], name: string): readonly Column[] {
  if (given.length !== columns.length) {
    fail(`${name} names ${given.length} roles for ${columns.length} columns`)
  }
  return given.map((role, at) => ({ ...(columns[at] ?? fail(`${name} has no column ${at}`)), role }))
}

function param(column: Column): string {
  return RESERVED.has(column.role) ? `${column.role}Term` : column.role
}

type Read = { readonly predicates: readonly Predicate[]; readonly declarations: { readonly [name: string]: Json } }

// A client's declarations in the writer's form, each a predicate stated per graph or a named type.
function readDeclarations(declarations: unknown): Read {
  const entries = [...members(declarations, 'The declarations')].map(([name, entry]) => [name, members(entry, name)] as const)
  const named = new Map(entries.flatMap(([name, found]) => (found.has('context') ? [] : [[name, found.get('value')] as const])))
  const types = new Types(named, 'writer')
  const predicates: Predicate[] = []
  const written: [string, Json][] = []
  for (const [name, found] of entries) {
    if (!found.has('context')) {
      if (!found.has('value')) {
        fail(`${name} has neither context nor value`)
      }
      only(found, ['value'], name)
      written.push([name, { value: types.of(found.get('value'), `${name}.value`) }])
      continue
    }
    only(found, ['context', 'value', 'values', 'written'], name)
    const context = list(found.get('context'), `${name}.context`)
    const value = found.get('value')
    const values = found.get('values')
    if (value !== undefined && values !== undefined) {
      fail(`${name} has both value and values`)
    }
    const typed = values !== undefined ? list(values, `${name}.values`) : value !== undefined ? [value] : []
    const columns: Column[] = [
      ...context.map((sort, at) => termColumn(sort, `${name}.context.${at}`)),
      ...typed.map((_, at) => ({ value: at, role: 'value' })),
    ]
    predicates.push({ name, columns: defaultRoles(columns), stated: true })
    const declared: { [key: string]: Json } = { context: context.map(sortJson) }
    if (values !== undefined) {
      declared['values'] = typed.map((item, at) => types.of(item, `${name}.values.${at}`))
    } else if (value !== undefined) {
      declared['value'] = types.of(value, `${name}.value`)
    }
    const flag = found.get('written')
    if (flag !== undefined) {
      declared['written'] = typeof flag === 'boolean' ? flag : fail(`${name}.written is true or false`)
    }
    written.push([name, declared])
  }
  return { predicates, declarations: Object.fromEntries(written) }
}

// Names and sources go into the generated module's comments.
function commentable(text: string): boolean {
  return !/\*\/|[\n\r\u2028\u2029]/.test(text)
}

function sourceOf(options: MicroSBOMModuleOptions): string {
  return commentable(options.source) ? options.source : fail(`The source ${JSON.stringify(options.source)} holds a line break or */`)
}

function identifier(name: string): boolean {
  return /^[A-Za-z_$][\w$]*$/.test(name)
}

// `__proto__:` in an object literal sets the prototype; a computed key makes it a member.
function key(name: string): string {
  return name === '__proto__' ? `[${quoted(name)}]` : identifier(name) ? name : quoted(name)
}

function quoted(name: string): string {
  return `'${name.replaceAll('\\', '\\\\').replaceAll("'", "\\'")}'`
}

type Tree = Map<string, Tree | Predicate>

function tree(predicates: readonly Predicate[]): Tree {
  const root: Tree = new Map()
  for (const predicate of predicates) {
    const path = predicate.name.split('.')
    let at = root
    path.forEach((segment, depth) => {
      if (segment === '') {
        fail(`${predicate.name} has an empty name segment`)
      }
      if (!commentable(segment)) {
        fail(`${JSON.stringify(predicate.name)} holds a line break or */`)
      }
      const found = at.get(segment)
      if (depth === path.length - 1) {
        if (found instanceof Map) {
          fail(`${predicate.name} is also a namespace of other predicates`)
        }
        if (found !== undefined) {
          fail(`${predicate.name} is declared twice`)
        }
        at.set(segment, predicate)
        return
      }
      if (found === undefined) {
        const inner: Tree = new Map()
        at.set(segment, inner)
        at = inner
      } else if (found instanceof Map) {
        at = found
      } else {
        fail(`${found.name} is also a namespace of other predicates`)
      }
    })
  }
  return root
}

type Leaf = (predicate: Predicate, indent: string, form: 'method' | 'arrow') => string

function nested(branch: Tree, indent: string, leaf: Leaf): string {
  return [...branch]
    .map(([segment, node]) =>
      node instanceof Map ? `${indent}${key(segment)}: {\n${nested(node, `${indent}  `, leaf)}\n${indent}},` : leaf(node, indent, 'arrow'),
    )
    .join('\n')
}

function body(root: Tree, leaf: Leaf): string {
  return [...root]
    .map(([segment, node]) =>
      node instanceof Map ? `  readonly ${key(segment)} = {\n${nested(node, '    ', leaf)}\n  }` : leaf(node, '  ', 'method'),
    )
    .join('\n\n')
}

function signature(form: 'method' | 'arrow', name: string, generics: string, params: string, returned: string): string {
  return form === 'method' ? `${key(name)}${generics}(${params}): ${returned} {` : `${key(name)}: ${generics}(${params}): ${returned} =>`
}

function scopeLeaf(declarations: string): Leaf {
  return (predicate, indent, form) => {
    const declared = (at: number) => `FactDeclared<typeof ${declarations}, ${quoted(predicate.name)}, ${at}>`
    const slots = predicate.columns.map((column, at) => {
      const named = param(column)
      if ('value' in column) {
        const type = declared(column.value)
        return {
          param: `${named}?: FactValueSlot<${type}, E${at}>`,
          variable: `FactVar<FactValue<${type}>>`,
          call: `this.value<${type}>(${named})`,
          generic: `E${at} = ${type}`,
        }
      }
      if (column.sort === 'word') {
        return { param: `${named}?: FactWordSlot`, variable: "FactVar<'word'>", call: `this.word(${named})`, generic: undefined }
      }
      const sort = sortType(column.sort)
      if (typeof column.sort === 'string') {
        return { param: `${named}?: FactSlot<${sort}>`, variable: `FactVar<${sort}>`, call: `this.term(${sort}, ${named})`, generic: undefined }
      }
      const members = column.sort.map(quoted)
      return {
        param: `${named}?: A${at}`,
        variable: `FactVar<FactBoundSort<${sort}, A${at}>>`,
        call: `this.union<${members.join(' | ')}, A${at}>([${members.join(', ')}], ${named})`,
        generic: `A${at} extends FactSlot<${sort}> = undefined`,
      }
    })
    const generics = slots.flatMap((slot) => (slot.generic === undefined ? [] : [slot.generic]))
    const tuple = `readonly [${slots.map((slot) => slot.variable).join(', ')}]`
    const returned = predicate.stated ? `${tuple} & { readonly graph: FactVar<'graph'> }` : tuple
    const call = `this.${predicate.stated ? 'stated' : 'defined'}(${quoted(predicate.name)}, [${slots.map((slot) => slot.call).join(', ')}] as const)`
    const head = signature(form, predicate.name.split('.').at(-1) ?? predicate.name, generics.length === 0 ? '' : `<${generics.join(', ')}>`, slots.map((slot) => slot.param).join(', '), returned)
    const doc = `${indent}/** \`${predicate.name}(${predicate.columns.map((column) => column.role).join(', ')})\`, ${predicate.stated ? 'stated' : 'identifying'}. */`
    return form === 'method' ? `${doc}\n${indent}${head}\n${indent}  return ${call}\n${indent}}` : `${doc}\n${indent}${head}\n${indent}  ${call},`
  }
}

function statementLeaf(declarations: string, subject: string): Leaf {
  return (predicate, indent, form) => {
    const name = quoted(predicate.name)
    const values = predicate.columns.flatMap((column, at) => ('value' in column ? [{ param: param(column), at: column.value }] : []))
    const params = [
      `subject: ${subject}<(typeof ${declarations})[${name}]['context']>`,
      ...values.map((value) => `${value.param}: FactDeclaredValue<typeof ${declarations}, ${name}, ${value.at}>`),
    ].join(', ')
    const call = `this.stated(${name}, subject, [${values.map((value) => value.param).join(', ')}])`
    const head = signature(form, predicate.name.split('.').at(-1) ?? predicate.name, '', params, 'void')
    return form === 'method' ? `${indent}${head}\n${indent}  ${call}\n${indent}}` : `${indent}${head} ${call},`
  }
}

function closes(predicate: Predicate): boolean {
  const [from, to] = predicate.columns
  return (
    predicate.columns.length === 2 &&
    from !== undefined &&
    to !== undefined &&
    'sort' in from &&
    'sort' in to &&
    !sortsOf(from.sort).includes('word') &&
    sortsOf(from.sort).join() === sortsOf(to.sort).join()
  )
}

function sortsOf(sort: TermSort): readonly Member[] {
  return typeof sort === 'string' ? [sort] : sort
}

const closureLeaf: Leaf = (predicate, indent) => {
  const [column] = predicate.columns
  const held = column !== undefined && 'sort' in column ? column.sort : fail(`${predicate.name} closes over no term sort`)
  const sort = sortType(held)
  const name = key(predicate.name.split('.').at(-1) ?? predicate.name)
  if (typeof held === 'string') {
    const head = `${name}: (from?: FactSlot<${sort}>, to?: FactSlot<${sort}>, options: FactClosureOptions = {}): readonly [FactVar<${sort}>, FactVar<${sort}>] =>`
    return `${indent}${head}\n${indent}  this.closed(${quoted(predicate.name)}, [this.term(${sort}, from), this.term(${sort}, to)] as const, options),`
  }
  const members = held.map(quoted)
  const slot = (at: number, named: string) => `this.union<${members.join(' | ')}, A${at}>([${members.join(', ')}], ${named})`
  const head =
    `${name}: <A0 extends FactSlot<${sort}> = undefined, A1 extends FactSlot<${sort}> = undefined>(from?: A0, to?: A1, options: FactClosureOptions = {}): ` +
    `readonly [FactVar<FactBoundSort<${sort}, A0>>, FactVar<FactBoundSort<${sort}, A1>>] =>`
  return `${indent}${head}\n${indent}  this.closed(${quoted(predicate.name)}, [${slot(0, 'from')}, ${slot(1, 'to')}] as const, options),`
}

function refuseTaken(predicates: readonly Predicate[], taken: (segment: string) => boolean, of: string): void {
  for (const predicate of predicates) {
    const [first = ''] = predicate.name.split('.')
    if (taken(first)) {
      fail(`${predicate.name} takes the name ${first} of ${of}`)
    }
  }
}

function inherited(name: string): boolean {
  return name in Object.prototype
}

function member(name: string): string {
  return name === '__proto__' ? `[${JSON.stringify(name)}]` : JSON.stringify(name)
}

function literal(value: Json): string {
  if (typeof value !== 'object' || value === null) {
    return JSON.stringify(value)
  }
  if (isJsonObject(value)) {
    return `{${Object.entries(value).map(([name, inner]) => `${member(name)}:${literal(inner)}`).join(',')}}`
  }
  return `[${value.map(literal).join(',')}]`
}

function json(declarations: { readonly [name: string]: Json }): string {
  const entries = Object.entries(declarations).map(([name, entry]) => `  ${member(name)}: ${literal(entry)},`)
  return entries.length === 0 ? '{}' : `{\n${entries.join('\n')}\n}`
}

// What the builder would declare, so a module the writer refuses is never written.
function declaredByWriter(declarations: { readonly [name: string]: Json }): void {
  const builtIn = Object.keys(declarations).find((name) => Object.hasOwn(MICRO_SBOM_DECLARATIONS, name))
  if (builtIn !== undefined) {
    fail(`${builtIn} is declared by MicroSBOM`)
  }
  try {
    new (engine().NativeFactWriter)(JSON.stringify(Object.entries({ ...MICRO_SBOM_DECLARATIONS, ...declarations })))
  } catch (error) {
    throw engineError(error, (rule, message) => new GraphRecordError(rule, message))
  }
}

/** A client's module of `declarations`, a JSON object in the writer's form: their typed constant, query scope and statements, and its queries and builder. */
export function generateMicroSBOMModule(declarations: unknown, options: MicroSBOMModuleOptions): string {
  const read = readDeclarations(declarations)
  const scope = new MicroSBOMScope(false)
  const statements = new MicroSBOMStatements(() => {})
  refuseTaken(read.predicates, (first) => first in scope, 'a scope member or MicroSBOM predicate')
  refuseTaken(read.predicates, (first) => first in statements, 'a statement member or MicroSBOM predicate')
  const root = tree(read.predicates)
  declaredByWriter(read.declarations)
  const closing = read.predicates.filter(closes)
  const closures =
    closing.length === 0
      ? ''
      : `  override get closure() {\n    return {\n      ...super.closure,\n${nested(tree(closing), '      ', closureLeaf)}\n    }\n  }\n\n`
  return `// Generated from ${sourceOf(options)}; regenerate it rather than edit it.
import { MicroSBOMBuilder } from '@socketsecurity/micrograph/fact-builder'
import {
  MICRO_SBOM_DECLARATIONS,
  MicroSBOMScope,
  MicroSBOMStatements,
  microSBOMQueriesOf,
} from '@socketsecurity/micrograph/micro-sbom-facts'

import type { MicroSBOMDeclarations, MicroSBOMSubjectFor } from '@socketsecurity/micrograph/fact-builder'
import type {
  FactBoundSort,
${closing.length === 0 ? '' : '  FactClosureOptions,\n'}  FactDeclared,
  FactDeclaredValue,
  FactSlot,
  FactUnion,
  FactValue,
  FactValueSlot,
  FactVar,
  FactWordSlot,
} from '@socketsecurity/micrograph/fact-query'
import type { MicroSBOMQueries } from '@socketsecurity/micrograph/micro-sbom-facts'

export const DECLARATIONS = ${json(read.declarations)} as const satisfies MicroSBOMDeclarations

/** A \`match\`'s patterns over MicroSBOM's predicates and these. */
export class Scope extends MicroSBOMScope {
${closures}${body(root, scopeLeaf('DECLARATIONS'))}
}

/** Statements of MicroSBOM's predicates and these. */
export class Statements extends MicroSBOMStatements {
${body(root, statementLeaf('DECLARATIONS', 'MicroSBOMSubjectFor'))}
}

export function queries(): MicroSBOMQueries<Scope> {
  return microSBOMQueriesOf((recording) => new Scope(recording))
}

export function builder(): MicroSBOMBuilder<Statements> {
  return new MicroSBOMBuilder(MICRO_SBOM_DECLARATIONS, DECLARATIONS, (state) => new Statements(state))
}
`.replaceAll(/\n\n\n+/g, '\n\n').replaceAll('{\n\n}', '{}')
}

/** Throws naming `path` where it is not the module `declarations` generate. */
export function checkMicroSBOMModule(declarations: unknown, path: string, options: MicroSBOMModuleOptions): void {
  if (readFileSync(path, 'utf8') !== generateMicroSBOMModule(declarations, options)) {
    throw new Error(`${path} is not the module ${options.source} generates; regenerate it`)
  }
}

const SUBJECTS: ReadonlyMap<string, readonly Member[]> = new Map([
  ['producer', []],
  ['package', ['word']],
  ['producerPackage', ['word']],
  ['workspace', ['workspace']],
  ['member', ['workspace', 'word']],
  ['group', ['workspace', 'word', 'group']],
  ['use', ['workspace', 'word', 'group', 'dependency']],
  ['memberDependency', ['workspace', 'word', 'dependency']],
])

// The predicates the spec declares, then the format's built-ins of a registry the spec does not name, as its engine reads them.
function specPredicates(spec: ReadonlyMap<string, unknown>, registries: readonly unknown[]): Read {
  const types = new Types(members(spec.get('types') ?? {}, 'The spec types'), 'spec')
  const predicates: Predicate[] = []
  const declarations: [string, Json][] = []
  const declare = (name: string, context: readonly TermSort[], values: readonly Json[]) => {
    declarations.push([
      name,
      {
        context: [...context],
        ...(values.length === 1 && values[0] !== undefined ? { value: values[0] } : { values }),
      },
    ])
  }
  for (const [place, stated] of [['define', false], ['state', true]] as const) {
    for (const [at, entry] of list(spec.get(place) ?? [], place).entries()) {
      const found = members(entry, `${place}.${at}`)
      const name = text(found.get('name'), `${place}.${at}.name`)
      const context: TermSort[] = []
      const values: Json[] = []
      const columns = list(found.get('columns'), `${name}.columns`).map((column, index): Column => {
        if (typeof column === 'string' || Array.isArray(column)) {
          if (values.length > 0) {
            fail(`${name} has a term column after a value column`)
          }
          const term = termColumn(column, `${name}.columns.${index}`)
          context.push(term.sort)
          return term
        }
        values.push(types.of(column, `${name}.columns.${index}`))
        return { value: values.length - 1, role: 'value' }
      })
      const given = found.get('roles')
      const named =
        given === undefined
          ? defaultRoles(columns)
          : givenRoles(columns, list(given, `${name}.roles`).map((role, index) => text(role, `${name}.roles.${index}`)), name)
      predicates.push({ name, columns: named, stated })
      if (values.length > 0) {
        if (!stated) {
          fail(`${name} is identifying and has a value column`)
        }
        declare(name, context, values)
      }
    }
  }
  for (const registry of registries) {
    const found = members(registry, 'A registry')
    const registered = new Types(members(found.get('types') ?? {}, 'A registry types'), 'spec')
    for (const [at, entry] of list(found.get('overlays'), 'A registry overlays').entries()) {
      const overlay = members(entry, `overlays.${at}`)
      const given = text(overlay.get('name'), `overlays.${at}.name`)
      const name = given === 'declarations' ? 'declaredAt' : given === 'producer' ? 'generatedBy' : given
      if (predicates.some((predicate) => predicate.name === name)) {
        continue
      }
      const subject = text(overlay.get('subject'), `${name}.subject`)
      const context = SUBJECTS.get(subject) ?? fail(`${name} has no subject ${subject}`)
      const columns: Column[] = [...context.map((sort) => ({ sort, role: sort })), { value: 0, role: 'value' }]
      predicates.push({ name, columns: defaultRoles(columns), stated: true })
      declare(name, context, [registered.of(overlay.get('value'), `${name}.value`)])
    }
  }
  return { predicates, declarations: Object.fromEntries(declarations) }
}

/** This repository's MicroSBOM module, of the spec engine's `spec` and the format's built-in `registries`. */
export function generateMicroSBOMSpecModule(specification: unknown, registries: readonly unknown[], options: MicroSBOMModuleOptions): string {
  const spec = members(specification, 'The spec')
  const read = specPredicates(spec, registries)
  refuseTaken(read.predicates, (first) => first in FactScope.prototype || first === 'walk' || first === 'closure', 'a scope member')
  refuseTaken(read.predicates, (first) => STATEMENT_MEMBERS.has(first) || inherited(first), 'a statement member')
  const byName = (name: string) => read.predicates.find((predicate) => predicate.name === name) ?? fail(`The spec declares no predicate ${name}`)
  const walks = [...members(spec.get('walks'), 'The spec walks')].map(([walk, entry]) => {
    const from = single(sortOf(members(entry, walk).get('from'), `${walk}.from`), `${walk}.from`)
    return { walk, from: quoted(from) }
  })
  const domain = members(spec.get('domain'), 'The spec domain')
  const sources = byName(text(domain.get('sources'), 'domain.sources'))
  const sourceVariables = sources.columns.map((column) =>
    'sort' in column ? `FactVar<${sortType(column.sort)}>` : `FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, ${quoted(sources.name)}, ${column.value}>>>`,
  )
  const sortNames = list(spec.get('sorts'), 'The spec sorts').map((sort, at) => quoted(text(members(sort, `sorts.${at}`).get('name'), `sorts.${at}.name`)))
  const walkMembers = walks.map(
    ({ walk, from }) =>
      `    ${key(walk)}: (source?: FactSlot<${from}>, node?: FactSlot<'dependency'>): readonly [FactVar<${from}>, FactVar<'dependency'>] =>\n` +
      `      this.walked(${quoted(walk)}, [this.term(${from}, source), this.term('dependency', node)] as const),`,
  )
  const stating = read.predicates.filter((predicate) => predicate.stated && predicate.columns.some((column) => 'value' in column))
  return `// Generated from ${sourceOf(options)}; regenerate it rather than edit it.
import { MicroSBOMBuilder } from './builder.js'
import { FactQueries, FactScope } from './query.js'

import type { MicroSBOMDeclarations, MicroSBOMHandleFor, MicroSBOMState, MicroSBOMSubject } from './builder.js'
import type {
  FactBoundSort,
  FactClosureOptions,
  FactDeclared,
  FactDeclaredValue,
  FactSlot,
  FactUnion,
  FactValue,
  FactValueSlot,
  FactVar,
  FactWordSlot,
} from './query.js'

/** The value columns of MicroSBOM's stated predicates, in the writer's form. */
export const MICRO_SBOM_DECLARATIONS = ${json(read.declarations)} as const satisfies MicroSBOMDeclarations

/** MicroSBOM's sorts, walks and domain, as its queries read them. */
export type MicroSBOMShape = {
  readonly sorts: ${sortNames.join(' | ')}
  readonly walks: { ${walks.map(({ walk, from }) => `readonly ${key(walk)}: ${from}`).join('; ')} }
  readonly walk: ${quoted(text(domain.get('walk'), 'domain.walk'))}
  readonly sources: readonly [${sourceVariables.join(', ')}]
}

/** A \`match\`'s patterns over MicroSBOM's predicates, walks and closures. */
export class MicroSBOMScope extends FactScope {
  readonly walk = {
${walkMembers.join('\n')}
  }

  get closure() {
    return {
${nested(tree(read.predicates.filter(closes)), '      ', closureLeaf)}
    }
  }

${body(tree(read.predicates), scopeLeaf('MICRO_SBOM_DECLARATIONS'))}
}

/** Statements of MicroSBOM's stated predicates with values, each of its own subject. */
export class MicroSBOMStatements {
  readonly #state: MicroSBOMState

  constructor(state: MicroSBOMState) {
    this.#state = state
  }

  protected stated(name: string, subject: MicroSBOMSubject, values: readonly unknown[]): void {
    this.#state(name, subject, values)
  }

${body(tree(stating), statementLeaf('MICRO_SBOM_DECLARATIONS', 'MicroSBOMHandleFor'))}
}

export type MicroSBOMQueries<Scope extends MicroSBOMScope = MicroSBOMScope> = FactQueries<MicroSBOMShape, Scope>

/** Queries whose patterns \`scope\` makes. */
export function microSBOMQueriesOf<Scope extends MicroSBOMScope>(scope: (recording: boolean) => Scope): MicroSBOMQueries<Scope> {
  return new FactQueries<MicroSBOMShape, Scope>(scope, ($) => $.${key(sources.name)}(), [${sources.columns.map((column) => quoted(`?${column.role}`)).join(', ')}])
}

export function microSBOMQueries(): MicroSBOMQueries {
  return microSBOMQueriesOf((recording) => new MicroSBOMScope(recording))
}

export function microSBOMBuilder(): MicroSBOMBuilder<MicroSBOMStatements> {
  return new MicroSBOMBuilder(MICRO_SBOM_DECLARATIONS, {}, (state) => new MicroSBOMStatements(state))
}
`
}
