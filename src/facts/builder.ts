import { engine } from '../engine/engine.js'
import { IntColumn } from '../util/int-column.js'
import { FactsSBOMDocument } from './document.js'

import type { GraphDeclaredValue, GraphTypeDeclaration } from '../overlay/overlay-type-declarations.js'
import type { NativeFactWriter } from '../query/graph-query-native.js'
import type { FACTS_SBOM_DECLARATIONS } from './facts-sbom-facts.generated.js'
import type { FactDeclared } from './query.js'

export type FactsSBOMTermSort = 'word' | 'workspace' | 'group' | 'dependency'

/** A sort of term a predicate's column takes (§0); a list of two or more is a column taking any of them. */
export type FactsSBOMSort = FactsSBOMTermSort | readonly FactsSBOMTermSort[]

/** A predicate's signature (§8): the sorts of its term columns, then the type of its one value column as `value`, or of each as `values`; `written: false` keeps its facts out of the text. */
export type FactsSBOMPredicateDeclaration = {
  readonly context: readonly FactsSBOMSort[]
  readonly written?: boolean
} & (
  | { readonly value?: GraphTypeDeclaration; readonly values?: never }
  | { readonly value?: never; readonly values: readonly GraphTypeDeclaration[] }
)

/** A named type (§8), which value types name as `{ type: 'ref', name, value }`. */
export type FactsSBOMNamedTypeDeclaration = { readonly value: GraphTypeDeclaration; readonly context?: never }

/** Predicates and named types by name, in the writer's form. */
export type FactsSBOMDeclarations = {
  readonly [name: string]: FactsSBOMPredicateDeclaration | FactsSBOMNamedTypeDeclaration
}

/** States predicate `name` of `subject`, with a value for each of its value columns. */
export type FactsSBOMState = (name: string, subject: FactsSBOMSubject, values: readonly unknown[]) => void

const WHOLE = 0
const ONE = 1
const GROUP = 2
const GROUP_DEPENDENCY = 3
const MEMBER_DEPENDENCY = 4
const TERMS = 5
const WORD_TERM = 0
const WORKSPACE_TERM = 1
const GROUP_TERM = 2
const GROUP_DEPENDENCY_TERM = 3
const MEMBER_DEPENDENCY_TERM = 4
const TERM_WIDTH = 3
const UNRESOLVED = 1
const INCOMPLETE = 2
// Bound what a producer's statements about itself and its packages hold before the engine takes them.
const PRODUCER_ROWS = 5 << 16
const PRODUCER_TEXT = 1 << 24

function flag(flags: IntColumn, at: number, bit: number): void {
  flags.set(at, flags.at(at) | bit)
}

function unsigned(column: IntColumn): Uint32Array {
  return new Uint32Array(column.values.buffer, 0, column.length)
}

const encoder = new TextEncoder()

class Statements {
  readonly rows = new IntColumn()
  readonly terms = new IntColumn()
  readonly ends = new IntColumn()
  #texts = new Uint8Array(1 << 10)
  #length = 0

  push(predicate: number, shape: number, a: number, b: number, values: readonly unknown[]): void {
    const texts = values.map((value) => {
      const text: string | undefined = JSON.stringify(value)
      if (text === undefined) {
        throw new Error(`${String(value)} is no JSON value`)
      }
      return text
    })
    this.rows.push(predicate)
    this.rows.push(shape)
    this.rows.push(a)
    this.rows.push(b)
    this.rows.push(texts.length)
    for (const text of texts) {
      this.#text(text)
    }
  }

  pushTerms(predicate: number, values: readonly unknown[], encode: (terms: IntColumn) => void): void {
    const start = this.terms.length / TERM_WIDTH
    encode(this.terms)
    this.push(predicate, TERMS, start, this.terms.length / TERM_WIDTH - start, values)
  }

  get texts(): Uint8Array {
    return this.#texts.subarray(0, this.#length)
  }

  #text(text: string): number {
    // UTF-8 takes at most 3 bytes for each UTF-16 unit.
    const room = this.#length + 3 * text.length
    if (room > this.#texts.length) {
      const grown = new Uint8Array(Math.max(room, 2 * this.#texts.length))
      grown.set(this.texts)
      this.#texts = grown
    }
    this.#length += encoder.encodeInto(text, this.#texts.subarray(this.#length)).written
    return this.ends.push(this.#length)
  }
}

class WorkspaceInput {
  readonly words: string[] = []
  readonly entries = new IntColumn()
  readonly entryFlags = new IntColumn()
  readonly dependsOn = new IntColumn()
  readonly members = new IntColumn()
  readonly roots = new IntColumn()
  readonly memberPackages = new IntColumn()
  readonly groups = new IntColumn()
  readonly groupFlags = new IntColumn()
  readonly direct = new IntColumn()
  readonly statements = new Statements()

  word(text: string): number {
    return this.words.push(text) - 1
  }

  entry(entry: number): number {
    this.entryFlags.push(0)
    return this.entries.push(entry)
  }

}

type Builder = FactsSBOMBuilder<unknown>

type Settled = { readonly writer: NativeFactWriter; settle(promise: Promise<unknown>): void; opened(by: number): void }

let settledOf: (builder: Builder) => Settled
let stateOn: (subject: FactsSBOMSubject, predicate: number, values: readonly unknown[]) => void
let inputOf: (workspace: FactsSBOMWorkspace) => WorkspaceInput
let entryOf: (entry: FactsSBOMEntry, workspace: FactsSBOMWorkspace) => number
let flush: (producer: FactsSBOMProducer, past: number) => void
let statePackage: (producer: FactsSBOMProducer, predicate: number, id: string, values: readonly unknown[]) => void
let stateTerms: (producer: FactsSBOMProducer, predicate: number, values: readonly unknown[], encode: Encode) => void
let memberEntry: (member: FactsSBOMMember, workspace: FactsSBOMWorkspace) => number
let memberIndex: (member: FactsSBOMMember, workspace: FactsSBOMWorkspace) => number
let termOf: (subject: FactsSBOMSubject) => TermNumbers
let builderOf: (subject: FactsSBOMSubject) => Builder
let producerOf: (workspace: FactsSBOMWorkspace) => FactsSBOMProducer
let graphOf: (producer: FactsSBOMProducer) => number

type TermNumbers = readonly [workspace: FactsSBOMWorkspace, tag: number, a: number, b: number]
type Encode = (terms: IntColumn, word: (text: string) => number) => void

/** What a statement is about: a producer, package, workspace, member, group, or what an entry brings into a member or group. */
export abstract class FactsSBOMSubject {
  readonly #builder: Builder

  protected constructor(builder: Builder) {
    this.#builder = builder
  }

  protected abstract stated(predicate: number, values: readonly unknown[]): void

  protected term(): TermNumbers {
    throw new Error('Not a term')
  }

  static {
    stateOn = (subject, predicate, values) => subject.stated(predicate, values)
    termOf = (subject) => subject.term()
    builderOf = (subject) => subject.#builder
  }
}

/** A producer's graph (§1): what one producer states. */
export class FactsSBOMProducer extends FactsSBOMSubject {
  readonly #graph: number
  #words: string[] = []
  #statements = new Statements()

  constructor(builder: Builder, graph: number) {
    super(builder)
    this.#graph = graph
  }

  /** A workspace of this producer; its facts reach the builder at `commit`. */
  workspace(): FactsSBOMWorkspace {
    return new FactsSBOMWorkspace(this)
  }

  /** Package `id`, as the subject of this producer's statements. */
  package(id: string): FactsSBOMPackage {
    return new FactsSBOMPackage(this, id)
  }

  /** `terms` as the subject of a predicate of any signature; workspace terms must be of one of this producer's workspaces. */
  terms<const T extends readonly FactsSBOMTerm[]>(...terms: T): FactsSBOMTerms<T> {
    return new FactsSBOMTerms(this, terms)
  }

  protected override stated(predicate: number, values: readonly unknown[]): void {
    this.#push(predicate, WHOLE, 0, values)
  }


  #push(predicate: number, shape: number, a: number, values: readonly unknown[]): void {
    this.#statements.push(predicate, shape, a, 0, values)
    this.#flush(PRODUCER_ROWS)
  }

  #flush(past: number): void {
    if (this.#statements.rows.length < past && this.#statements.texts.length < PRODUCER_TEXT) {
      return
    }
    const { writer, settle } = settledOf(builderOf(this))
    settle(
      writer.state(
        this.#graph,
        this.#words,
        unsigned(this.#statements.rows),
        unsigned(this.#statements.terms),
        this.#statements.texts,
        unsigned(this.#statements.ends),
      ),
    )
    this.#words = []
    this.#statements = new Statements()
  }

  static {
    flush = (producer, past) => producer.#flush(past)
    statePackage = (producer, predicate, id, values) => producer.#push(predicate, ONE, producer.#words.push(id) - 1, values)
    stateTerms = (producer, predicate, values, encode) => {
      producer.#statements.pushTerms(predicate, values, (terms) => encode(terms, (text) => producer.#words.push(text) - 1))
      producer.#flush(PRODUCER_ROWS)
    }
    graphOf = (producer) => producer.#graph
  }
}

/** A package, as the subject of one producer's statements. */
export class FactsSBOMPackage extends FactsSBOMSubject {
  readonly #producer: FactsSBOMProducer
  readonly #id: string

  constructor(producer: FactsSBOMProducer, id: string) {
    super(builderOf(producer))
    this.#producer = producer
    this.#id = id
  }

  protected override stated(predicate: number, values: readonly unknown[]): void {
    statePackage(this.#producer, predicate, this.#id, values)
  }

}

/** A workspace (§1): its members, their groups, and the lockfile entries they depend on. */
export class FactsSBOMWorkspace extends FactsSBOMSubject {
  readonly #producer: FactsSBOMProducer
  readonly #graph: number
  #input: WorkspaceInput | undefined = new WorkspaceInput()

  constructor(producer: FactsSBOMProducer) {
    super(builderOf(producer))
    this.#producer = producer
    this.#graph = graphOf(producer)
    settledOf(builderOf(this)).opened(1)
  }

  static {
    inputOf = (workspace) => {
      if (workspace.#input === undefined) {
        throw new Error('The workspace is committed')
      }
      return workspace.#input
    }
    producerOf = (workspace) => workspace.#producer
  }

  /** Its member keyed `key`. */
  member(key: string): FactsSBOMMember {
    const input = inputOf(this)
    return new FactsSBOMMember(this, input.members.push(input.word(key)))
  }

  /** A lockfile entry resolved to package `id`; each call is an entry of its own. */
  dependency(id: string): FactsSBOMDependency {
    const input = inputOf(this)
    return new FactsSBOMDependency(this, input.entry(input.word(id)))
  }

  /** A lockfile entry for `member` as another member's dependency; each call is an entry of its own. */
  module(member: FactsSBOMMember): FactsSBOMDependency {
    return new FactsSBOMDependency(this, inputOf(this).entry(~memberIndex(member, this)))
  }

  /** Encodes the workspace and states its facts; rejects naming each statement whose subject reaches nothing, the rest stated. */
  async commit(): Promise<void> {
    const input = inputOf(this)
    this.#input = undefined
    const { writer, settle, opened } = settledOf(builderOf(this))
    let committed: Promise<string[]>
    try {
      committed = writer.commit(
        this.#graph,
        input.words,
        input.entries.view(0, input.entries.length),
        unsigned(input.entryFlags),
        unsigned(input.dependsOn),
        unsigned(input.members),
        unsigned(input.roots),
        unsigned(input.memberPackages),
        unsigned(input.groups),
        unsigned(input.groupFlags),
        unsigned(input.direct),
        unsigned(input.statements.rows),
        unsigned(input.statements.terms),
        input.statements.texts,
        unsigned(input.statements.ends),
      )
    } catch (error: unknown) {
      committed = Promise.reject(error)
    }
    settle(committed)
    opened(-1)
    const unnamed = await committed
    if (unnamed.length > 0) {
      throw new Error(unnamed.join('\n'))
    }
  }

  protected override stated(predicate: number, values: readonly unknown[]): void {
    inputOf(this).statements.push(predicate, WHOLE, 0, 0, values)
  }

  protected override term(): TermNumbers {
    return [this, WORKSPACE_TERM, 0, 0]
  }

}

/** What a group or entry depends on: an entry, or a member of the same workspace as its one `module` entry. */
export type FactsSBOMEntry = FactsSBOMDependency | FactsSBOMMember

/** A lockfile entry (§1): one resolution of a package or member, and what it brings in. */
export class FactsSBOMDependency {
  readonly #workspace: FactsSBOMWorkspace
  readonly #entry: number

  constructor(workspace: FactsSBOMWorkspace, entry: number) {
    this.#workspace = workspace
    this.#entry = entry
  }

  /** States that it depends on each of `entries`. */
  dependsOn(...entries: FactsSBOMEntry[]): this {
    const { dependsOn } = inputOf(this.#workspace)
    for (const entry of entries) {
      dependsOn.push(this.#entry)
      dependsOn.push(entryOf(entry, this.#workspace))
    }
    return this
  }

  unresolved(): this {
    flag(inputOf(this.#workspace).entryFlags, this.#entry, UNRESOLVED)
    return this
  }

  incomplete(): this {
    flag(inputOf(this.#workspace).entryFlags, this.#entry, INCOMPLETE)
    return this
  }

  static {
    entryOf = (entry, workspace) => {
      if (entry instanceof FactsSBOMDependency) {
        if (entry.#workspace !== workspace) {
          throw new Error("The entry is another workspace's")
        }
        return entry.#entry
      }
      return memberEntry(entry, workspace)
    }
  }
}

/** A workspace's member (§1): a project its producer resolves. */
export class FactsSBOMMember extends FactsSBOMSubject {
  readonly #workspace: FactsSBOMWorkspace
  readonly #member: number
  #entry = -1
  #groups: Map<string, FactsSBOMGroup> | undefined

  constructor(workspace: FactsSBOMWorkspace, member: number) {
    super(builderOf(workspace))
    this.#workspace = workspace
    this.#member = member
  }

  static {
    memberIndex = (member, workspace) => {
      if (member.#workspace !== workspace) {
        throw new Error("The member is another workspace's")
      }
      return member.#member
    }
    memberEntry = (member, workspace) => {
      memberIndex(member, workspace)
      if (member.#entry < 0) {
        member.#entry = inputOf(member.#workspace).entry(~member.#member)
      }
      return member.#entry
    }
  }

  root(): this {
    inputOf(this.#workspace).roots.push(this.#member)
    return this
  }

  /** States that it is package `id`. */
  memberPackage(id: string): this {
    const input = inputOf(this.#workspace)
    input.memberPackages.push(this.#member)
    input.memberPackages.push(input.word(id))
    return this
  }

  /** Its group named `name`. */
  group(name: string): FactsSBOMGroup {
    this.#groups ??= new Map()
    let group = this.#groups.get(name)
    if (group === undefined) {
      const input = inputOf(this.#workspace)
      input.groups.push(this.#member)
      input.groups.push(input.word(name))
      group = new FactsSBOMGroup(this.#workspace, input.groupFlags.push(0))
      this.#groups.set(name, group)
    }
    return group
  }

  /** What `entry` brings into it, as the subject of statements. */
  dependency(entry: FactsSBOMEntry): FactsSBOMMemberDependency {
    return new FactsSBOMMemberDependency(this.#workspace, this.#member, entryOf(entry, this.#workspace))
  }

  protected override stated(predicate: number, values: readonly unknown[]): void {
    inputOf(this.#workspace).statements.push(predicate, ONE, this.#member, 0, values)
  }

}

/** A member's group (§1): the entries it lists as direct dependencies. */
export class FactsSBOMGroup extends FactsSBOMSubject {
  readonly #workspace: FactsSBOMWorkspace
  readonly #group: number

  constructor(workspace: FactsSBOMWorkspace, group: number) {
    super(builderOf(workspace))
    this.#workspace = workspace
    this.#group = group
  }

  /** States each of `entries` as a direct dependency. */
  direct(...entries: FactsSBOMEntry[]): this {
    const { direct } = inputOf(this.#workspace)
    for (const entry of entries) {
      direct.push(this.#group)
      direct.push(entryOf(entry, this.#workspace))
    }
    return this
  }

  unresolved(): this {
    flag(inputOf(this.#workspace).groupFlags, this.#group, UNRESOLVED)
    return this
  }

  incomplete(): this {
    flag(inputOf(this.#workspace).groupFlags, this.#group, INCOMPLETE)
    return this
  }

  /** What `entry` brings into it, as the subject of statements. */
  dependency(entry: FactsSBOMEntry): FactsSBOMGroupDependency {
    return new FactsSBOMGroupDependency(this.#workspace, this.#group, entryOf(entry, this.#workspace))
  }

  protected override stated(predicate: number, values: readonly unknown[]): void {
    inputOf(this.#workspace).statements.push(predicate, GROUP, this.#group, 0, values)
  }

  protected override term(): TermNumbers {
    return [this.#workspace, GROUP_TERM, this.#group, 0]
  }

}

/** What an entry brings into a member, through any of its groups. */
export class FactsSBOMMemberDependency extends FactsSBOMSubject {
  readonly #workspace: FactsSBOMWorkspace
  readonly #member: number
  readonly #entry: number

  constructor(workspace: FactsSBOMWorkspace, member: number, entry: number) {
    super(builderOf(workspace))
    this.#workspace = workspace
    this.#member = member
    this.#entry = entry
  }

  protected override stated(predicate: number, values: readonly unknown[]): void {
    inputOf(this.#workspace).statements.push(predicate, MEMBER_DEPENDENCY, this.#member, this.#entry, values)
  }

  protected override term(): TermNumbers {
    return [this.#workspace, MEMBER_DEPENDENCY_TERM, this.#member, this.#entry]
  }

}

/** What an entry brings into one group. */
export class FactsSBOMGroupDependency extends FactsSBOMSubject {
  readonly #workspace: FactsSBOMWorkspace
  readonly #group: number
  readonly #entry: number

  constructor(workspace: FactsSBOMWorkspace, group: number, entry: number) {
    super(builderOf(workspace))
    this.#workspace = workspace
    this.#group = group
    this.#entry = entry
  }

  protected override stated(predicate: number, values: readonly unknown[]): void {
    inputOf(this.#workspace).statements.push(predicate, GROUP_DEPENDENCY, this.#group, this.#entry, values)
  }

  protected override term(): TermNumbers {
    return [this.#workspace, GROUP_DEPENDENCY_TERM, this.#group, this.#entry]
  }

}

/** A term of a `terms` subject: a word by its text, a workspace, a group, or what an entry brings into a member or group. */
export type FactsSBOMTerm = string | FactsSBOMWorkspace | FactsSBOMGroup | FactsSBOMMemberDependency | FactsSBOMGroupDependency

/** Terms of a producer, or of one of its workspaces, as the subject of a predicate whose context they fit; one fact for each choice of the dependencies its terms bring in. */
export class FactsSBOMTerms<T extends readonly FactsSBOMTerm[]> extends FactsSBOMSubject {
  readonly terms: T
  readonly #producer: FactsSBOMProducer
  readonly #workspace: FactsSBOMWorkspace | undefined

  constructor(producer: FactsSBOMProducer, terms: T) {
    super(builderOf(producer))
    let workspace: FactsSBOMWorkspace | undefined
    for (const term of terms) {
      if (typeof term === 'string') {
        continue
      }
      const [own] = termOf(term)
      if (workspace === undefined) {
        if (producerOf(own) !== producer) {
          throw new Error("The workspace is another producer's")
        }
        workspace = own
      } else if (own !== workspace) {
        throw new Error('Terms are of one workspace')
      }
    }
    this.#producer = producer
    this.#workspace = workspace
    this.terms = terms
  }

  protected override stated(predicate: number, values: readonly unknown[]): void {
    const encode: Encode = (column, word) => {
      for (const term of this.terms) {
        const [, tag, a, b] = typeof term === 'string' ? [undefined, WORD_TERM, word(term), 0] : termOf(term)
        column.push(tag)
        column.push(a)
        column.push(b)
      }
    }
    if (this.#workspace === undefined) {
      stateTerms(this.#producer, predicate, values, encode)
      return
    }
    const input = inputOf(this.#workspace)
    input.statements.pushTerms(predicate, values, (column) => encode(column, (text) => input.word(text)))
  }

}

type FactsSBOMTermFor<S> = S extends 'word'
  ? string
  : S extends 'workspace'
    ? FactsSBOMWorkspace
    : S extends 'group'
      ? FactsSBOMGroup
      : S extends 'dependency'
        ? FactsSBOMMemberDependency | FactsSBOMGroupDependency
        : S extends readonly (infer U)[]
          ? FactsSBOMTermFor<U>
          : never

/** The terms a context `C` takes, a column of a union taking any of its sorts. */
export type FactsSBOMTermsFor<C> = Extract<{ readonly [K in keyof C]: FactsSBOMTermFor<C[K]> }, readonly FactsSBOMTerm[]>

/** The subjects a predicate of context `C` takes; a group stands for each dependency it brings in. */
export type FactsSBOMSubjectFor<C> = FactsSBOMTerms<FactsSBOMTermsFor<C>> | FactsSBOMHandleFor<C>

/** The handle of a predicate of context `C` is stated of: a group also stands for each dependency it brings in. */
export type FactsSBOMHandleFor<C> = C extends readonly []
  ? FactsSBOMProducer
  : C extends readonly ['word']
    ? FactsSBOMPackage
    : C extends readonly ['workspace']
      ? FactsSBOMWorkspace
      : C extends readonly ['workspace', 'word']
        ? FactsSBOMMember
        : C extends readonly ['workspace', 'word', 'group']
          ? FactsSBOMGroup
          : C extends readonly ['workspace', 'word', 'group', 'dependency']
            ? FactsSBOMGroup | FactsSBOMGroupDependency
            : C extends readonly ['workspace', 'word', 'dependency']
              ? FactsSBOMMemberDependency
              : never

/** A graph's own facts: who made it, and, where a resolver ran, its tool, source and run. */
export type FactsSBOMProducerAbout = {
  readonly tool?: string
  readonly source?: string
  readonly run?: string
  readonly generatedBy?: GraphDeclaredValue<FactDeclared<typeof FACTS_SBOM_DECLARATIONS, 'generatedBy', 0>>
}

/** Takes facts from several producers at once, each workspace encoded on the engine's threads at its commit. */
export class FactsSBOMBuilder<T> {
  /** Statements of each predicate the builder declares, by name, a dotted name nested. */
  readonly state: T
  readonly #writer: NativeFactWriter
  readonly #predicates = new Map<string, number>()
  readonly #producers: FactsSBOMProducer[] = []
  readonly #settling = new Set<Promise<void>>()
  readonly #failed: unknown[] = []
  #open = 0
  #finishing = false

  /** A builder of FactsSBOM's predicates `own` and those `declarations` declare (§8), which `statements` states through the state it is given. */
  constructor(own: typeof FACTS_SBOM_DECLARATIONS, declarations: FactsSBOMDeclarations, statements: (state: FactsSBOMState) => T) {
    const builtIn = Object.keys(declarations).find((name) => Object.hasOwn(own, name))
    if (builtIn !== undefined) {
      throw new Error(`${builtIn} is declared by FactsSBOM`)
    }
    const entries = Object.entries({ ...own, ...declarations })
    this.#writer = new (engine().NativeFactWriter)(JSON.stringify(entries))
    const ids = this.#writer.predicates()
    const predicates = entries.filter(([, declaration]) => 'context' in declaration)
    if (ids.length !== predicates.length) {
      throw new Error(`The engine declared ${ids.length} predicates of ${predicates.length}`)
    }
    predicates.forEach(([name], at) => {
      const id = ids[at]
      if (id !== undefined) {
        this.#predicates.set(name, id)
      }
    })
    this.state = statements((name, subject, values) => this.#stateOn(name, subject, values))
  }

  static {
    settledOf = (builder) => ({
      writer: builder.#writer,
      settle: (promise) => builder.#settle(promise),
      opened: (by) => {
        if (by > 0 && builder.#finishing) {
          throw new Error('The builder is finishing')
        }
        builder.#open += by
      },
    })
  }

  /** A producer's graph, stating what `about` gives. */
  producer(about: FactsSBOMProducerAbout): FactsSBOMProducer {
    if (this.#finishing) {
      throw new Error('The builder is finishing')
    }
    const listed = (text: string | undefined) => (text === undefined ? [] : [text])
    const graph = this.#writer.producer(listed(about.tool), listed(about.source), listed(about.run))
    const producer = new FactsSBOMProducer(this, graph)
    this.#producers.push(producer)
    if (about.generatedBy !== undefined) {
      this.#stateOn('generatedBy', producer, [about.generatedBy])
    }
    return producer
  }

  #stateOn(predicate: string, subject: FactsSBOMSubject, values: readonly unknown[]): void {
    const id = this.#predicates.get(predicate)
    if (id === undefined) {
      throw new Error(`No predicate ${predicate}`)
    }
    if (this.#finishing) {
      throw new Error('The builder is finishing')
    }
    if (builderOf(subject) !== this) {
      throw new Error("The subject is another builder's")
    }
    stateOn(subject, id, values)
  }

  /** The document of every fact stated, once every workspace is committed. */
  async finish(): Promise<FactsSBOMDocument> {
    if (this.#open > 0) {
      throw new Error(`${this.#open} workspaces are not committed`)
    }
    this.#finishing = true
    for (const producer of this.#producers) {
      flush(producer, 1)
    }
    await Promise.all(this.#settling)
    const [failed] = this.#failed
    if (failed !== undefined) {
      throw failed
    }
    return new FactsSBOMDocument(await this.#writer.finish())
  }

  #settle(promise: Promise<unknown>): void {
    const settled: Promise<void> = promise.then(
      () => {
        this.#settling.delete(settled)
      },
      (error: unknown) => {
        this.#settling.delete(settled)
        this.#failed.push(error)
      },
    )
    this.#settling.add(settled)
  }
}
