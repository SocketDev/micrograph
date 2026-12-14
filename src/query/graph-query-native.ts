import type { GraphOccurrences, GraphQueryEnd, GraphQuerySort, GraphQueryValue } from './graph-query.js'

export const GRAPH_QUERY_NATIVE_VERSION = '0.0.1'

export type NativeListOptions = {
  readonly budget: number
  readonly timeLimitMs?: number
  readonly memoryLimit?: number
  readonly waitedMs: number
}

export type NativeSubjects = { paths(options: NativeListOptions): Promise<string> }

export type NativeUniverse = { nodes(options: NativeListOptions): Promise<string> }

/** A chunk's JSON, naming its own sets and universes by their index here. */
export type NativeChunk = {
  readonly json: string
  readonly sets: readonly NativeSubjects[]
  readonly universes: readonly NativeUniverse[]
}

export type NativeCursor = { next(maxBytes?: number, largestBytes?: number): Promise<NativeChunk>; close(): void }

export type NativeEngine = {
  overlayDeclarations(declarations: string): void
  overlayRevision(revision: number): void
  overlayValues(name: string, starts: Uint32Array, paths: Int32Array, texts: string[]): Promise<void>
  // Refuses with InvalidArg values of another overlay, or numbered apart from its positions.
  overlayValuesOf(name: string, values: NativeOverlayValues): void
  overlaysIn(node: string): string[]
  compile(node: string, limits: string | null): { readonly sort: GraphQuerySort; readonly params: string[] }
  start(node: string, params: string[], options: string): Promise<NativeCursor>
  defaultCacheLimit(): number
  setCacheLimit(bytes: number): void
  // Drops its memory now, or as a run in flight ends; every later call throws.
  close(): void
  heldBytes(): NativeEngineBytes
}

// The threads every engine, store and reader of the process runs its calls on, off the JS thread.
export type NativeEngineThreads = {
  readonly threads: number
  readonly running: number
  readonly queued: number
}

// What the whole engine draws against its memory limit, and how often it refused to draw more.
export type NativeEngineMemory = {
  readonly limit: number
  readonly used: number
  readonly refused: number
}

export type NativeEngineBytes = {
  readonly records: number
  readonly index: number
  readonly overlays: number
  readonly caches: number
}

export type NativeSpec = { compiled(): string }

// Where each node falls in the document a store writes: the nodes in position order, and each
// kind's block's count by kind index.
export type NativeNumbering = { readonly order: Int32Array; readonly counts: Uint32Array }

export type NativeMark = { readonly size: number; readonly strings: number }

export type NativeDocumentRecords = { readonly rows: NativeRows; readonly texts: string[] }

// Rows from a size on: kinds, forms, each row's kind's string columns as string ids (0 for none),
// and each of its form's lists by length and targets.
export type NativeRows = {
  readonly kinds: Int32Array
  readonly forms: Int32Array
  readonly strings: Int32Array
  readonly lists: Int32Array
}

export type NativeReached = { readonly nodes: Int32Array; readonly dropped: NativeUnknown[] }

// `part` names which of the other members are given: `block` by `key`, `member` by `block` and
// `key`, `overlay` by `name`, `declaration` by `at` and `name`.
export type NativeUnknown = {
  readonly part: string
  readonly block?: string
  readonly key?: string
  readonly name?: string
  readonly at?: number
}

// What a document's text read: a macrograph's micrograph and the parts its reader skipped; or,
// for a micrograph, no document and its text if kept.
export type NativeImported = {
  readonly document?: Uint8Array
  readonly micrograph?: Uint8Array
  readonly unknown: NativeUnknown[]
}

// A document's text, given a piece at a time; `push` settles once the reader takes the piece.
// `treeReads` counts the dependencies read to compare a macrograph with the one its graph writes,
// refused or not.
export type NativeTextReader = {
  read(): Promise<NativeImported>
  push(piece: Uint8Array): Promise<void>
  end(): void
  treeReads(): number
}

export type NativeValidation = {
  readonly problems: NativeProblem[]
  readonly unknown: NativeUnknown[]
  readonly unchecked: NativeProblem[]
}

// Inputs name stored nodes or each other, `~at` for input `at`. Each input is its kind, each of its
// kind's strings by its length in `text`, in turn, then each of its flags and its forms' slots,
// each name once, as a list by length and targets, which may repeat. -1 is absent, -3 another
// value, and -2 a flag's true. The engine picks the form. Refusals start `record:<rule>`, `text:` or
// `error:` and a newline, and leave the store as it was.
export type NativeStore = {
  readonly size: number
  close(): void
  heldBytes(): number
  add(input: Int32Array, text: string): number
  commit(inputs: Int32Array, text: string): Promise<Int32Array>
  mark(): NativeMark
  rollBack(mark: NativeMark): void
  load(document: Uint8Array): Promise<NativeNumbering>
  // Throws `record:<rule>` for a document holding node blocks or members the spec does not know,
  // unless `dropUnknown`, which resolves to what it dropped.
  addDocument(document: Uint8Array, dropUnknown: boolean): Promise<NativeUnknown[]>
  // What the roots among the first `size` nodes reach; no later node joins them. Throws as
  // `addDocument` does where the store holds what its spec does not know.
  reached(size: number, dropUnknown: boolean): Promise<NativeReached>
  // What of the document it loaded the spec does not know.
  readonly unknown: NativeUnknown[]
  addStore(reached: NativeReached): Promise<Int32Array>
  numbering(size: number): Promise<NativeNumbering>
  writtenNumbering(size: number): Promise<NativeNumbering>
  // A query engine over the first `size` nodes, as over the document loaded, unchanged, or else the one they write.
  engine(size: number, hasOverlays: boolean, unresolvedOverlays: string[], unresolvedKinds: Record<string, string>): Promise<NativeEngine>
  text(numbering: NativeNumbering): NativeText
  rows(from: number): NativeRows
  // The texts of string ids from `from` on; ids start at 1, the empty string's.
  texts(from: number): string[]
}

export type NativeProblem = {
  readonly rule: string
  readonly block?: string
  readonly at?: number
  readonly detail: string
}

export type NativeLockfileMember = {
  readonly groups: Uint32Array
  readonly declarationStarts: Uint32Array
  readonly declarations: Uint32Array
  // The groups' answers for the asked positions, group after group.
  readonly uses: Int32Array
}

export type NativeLockfileEncoding = {
  readonly contents: Int32Array
  readonly dependsOnStarts: Uint32Array
  readonly dependsOn: Uint32Array
  readonly dependencyOf: Int32Array
  readonly directStarts: Uint32Array
  readonly direct: Uint32Array
  readonly replacementStarts: Uint32Array
  // Each replacement's from, then its to.
  readonly replacements: Uint32Array
  readonly unreached: Uint32Array
}

// Contents are a label shifted left by the flag bits, plus a bit per flag. Lists are each list's
// start in their values, and one past the last. The arrays are copied before the call returns.
export type NativeLockfileWorkspace = {
  addMember(
    contents: Int32Array,
    childStarts: Uint32Array,
    children: Uint32Array,
    directStarts: Uint32Array,
    direct: Uint32Array,
    declarations: Uint32Array,
    asked: Uint32Array,
  ): Promise<NativeLockfileMember>
  // `rank` orders the labels, one per label.
  finish(rank: Uint32Array): Promise<NativeLockfileEncoding>
}

// A subject is a stored package, or `~k` for the member keyed `keys[k]`; flag bits are in the
// writer's order of the flags. The arrays are copied before the call returns.
export type NativeLockfileMemberInput = {
  readonly key: string
  readonly package?: number
  readonly groupNames: string[]
  readonly groupFlags: Uint32Array
  readonly directStarts: Uint32Array
  readonly direct: Uint32Array
  readonly subjects: Int32Array
  readonly keys: string[]
  readonly flags: Uint32Array
  readonly childStarts: Uint32Array
  readonly children: Uint32Array
  readonly declarations: Uint32Array
  readonly asked: Uint32Array
}

export type NativeLockfileWritten = {
  readonly workspace: number
  readonly members: Int32Array
  readonly groupStarts: Uint32Array
  readonly groups: Int32Array
  // Per dependency id, its dependency's node, or -1.
  readonly dependencies: Int32Array
}

// Writes to the store it is made for alone. `commit` writes the workspace rooted at the member
// keyed `root` as one batch, refused as `NativeStore.commit` refuses one.
export type NativeLockfileWriter = {
  addMember(member: NativeLockfileMemberInput): Promise<NativeLockfileMember>
  // `addMember` on this thread.
  addMemberNow(member: NativeLockfileMemberInput): NativeLockfileMember
  commit(store: NativeStore, root: string): Promise<NativeLockfileWritten>
}

// A document of facts (§0): its text comes in pieces of about `size` bytes, then null.
export type NativeFactDocument = {
  text(size: number): NativeFactText
  graphs(): number
  // Each graph's number of workspaces, in graph order.
  workspaces(): number[]
  words(): number
  // Throws `InvalidArg` for an index past the words.
  word(index: number): string
  wordOf(text: string): number | null
  // As `NativeFactWriter` takes them.
  declarations(): string
}

export type NativeFormBreak = { graph: number; workspace: number; detail: string }

// `stated`: the graph's claims of the package's `cyclonedx.<member>`s, a JSON object by member.
export type NativeCycloneDXComponent = { bomRef: string; package: boolean; dependsOn?: string[] | null; files: string[]; stated: string }

// A workspace's CycloneDX BOM but what the host states of its components.
export type NativeCycloneDXBom = {
  graph: number
  workspace: number
  root?: string | null
  components: NativeCycloneDXComponent[]
  compositions: { aggregate: string; dependencies: string[] }[]
  tools: { name: string; version?: string | null }[]
}

export type NativeFactText = {
  next(): Promise<Uint8Array | null>
  close(): void
}

// A document's fact query engine; its runs share it, each a cursor of chunks.
export type NativeFactEngine = {
  close(): void
  cacheLimit(): number
  setCacheLimit(bytes: number): void
  // Options: params, budget, timeLimitMs, memoryLimit, limits. Throws `query:<rule>` for a query
  // the compiler refuses.
  start(query: string, options: string): Promise<NativeFactCursor>
}

// A chunk's JSON, items of at most `maxBytes` or one item, then the end; a throw closes it.
export type NativeFactCursor = {
  next(maxBytes?: number): Promise<string>
  close(): void
}

// Rows of 5: predicate, subject shape, two subject numbers, value count. Shapes: 0 the producer
// or workspace, 1 a package or member, 2 a group, 3 a group's entry, 4 a member's entry, 5 `b`
// terms from `a` in `terms`, each (tag, a, b): 0 word `a`, 1 the workspace, 2 group `a`, 3 group
// `a`'s entry `b`, 4 member `a`'s entry `b`. Rows take their values in row order: JSON texts in
// `texts` as UTF-8, value `i` ending at `ends[i]`.
export type NativeFactWriter = {
  // Each declared predicate's id, in the order of the declarations.
  predicates(): number[]
  producer(tool: string[], source: string[], run: string[]): number
  state(
    producer: number,
    words: string[],
    rows: Uint32Array,
    terms: Uint32Array,
    texts: Uint8Array,
    ends: Uint32Array,
  ): Promise<void>
  // Entries are a word, or `~member`; pairs are (entry, entry), (member, word), (member, name word)
  // and (group, entry); flags 1 unresolved, 2 incomplete. Gives each statement naming no term.
  commit(
    producer: number,
    words: string[],
    entries: Int32Array,
    entryFlags: Uint32Array,
    dependsOn: Uint32Array,
    members: Uint32Array,
    roots: Uint32Array,
    memberPackages: Uint32Array,
    groups: Uint32Array,
    groupFlags: Uint32Array,
    direct: Uint32Array,
    rows: Uint32Array,
    terms: Uint32Array,
    texts: Uint8Array,
    ends: Uint32Array,
  ): Promise<string[]>
  finish(): Promise<NativeFactDocument>
}

// The root member's package first, then walk order; or why the producer is not one.
export type NativeSingleMember = {
  readonly unwritable?: string
  readonly packages: Int32Array
  readonly flags: Uint32Array
  readonly dependsOnStarts: Uint32Array
  readonly dependsOn: Int32Array
}

export type NativeValidateOptions = {
  readonly lockfileForm: boolean
  readonly itemBudget?: number
  readonly treeBudget?: number
}

export type NativeOverlayPaths = {
  readonly name: string
  readonly subject: string
  // Each path's node positions, a level after another.
  readonly paths: Int32Array
}

export type NativeDocumentOverlay = {
  readonly key: string
  readonly name: string
  readonly subject: string
  readonly repeatable: boolean
  // As JSON text.
  readonly value: string
  readonly uses: number[]
  readonly declared: boolean
  readonly registered: boolean
}

export type NativeDocumentType = {
  readonly name: string
  readonly shared: boolean
  // As JSON text.
  readonly value: string
  readonly uses: number[]
}

export type NativeDocumentOverlays = {
  readonly overlays: NativeDocumentOverlay[]
  readonly types: NativeDocumentType[]
}

declare const registryBrand: unique symbol

// An overlay registry compiled once for a spec: a handle with no members of its own.
export type NativeRegistry = { readonly [registryBrand]: never }

// Overlay values set on the subjects of one store's nodes, each overlay by the number `overlay`
// gives a registry's name, or `own` a host's key of another; `value` numbers a value's text once
// for `setValue`, which sets it as `set` does. `set` and `copy` refuse with
// `overlay:<rule>` as `documentOverlaysOf` does, `text:` for value text that is no I-JSON, and
// `error:` for a path whose nodes are not its subject's kinds; `begin` opens an atomic batch that
// `commit` keeps and `rollBack` drops whole. Values come back as the text of a JSON array of what
// their declared type (§8) accepted at `set`, `under`'s as one array of each subject's. `write`
// refuses with `error:` while a batch is open or a value names a subject the document has no path
// for. Each refuses once the store has rolled back nodes a value names.
// Neither the values nor the store may change until `write` settles.
export type NativeHeld = {
  close(): void
  overlay(key: string): number | null
  own(key: string, name: string, declarations: string | null, at: number | null): number
  set(overlay: number, path: Int32Array, value: string): void
  // Per value: its overlay, its path's length, its path, and its text's index in `texts`.
  setMany(rows: Int32Array, texts: string[]): void
  value(text: string): number
  setValue(overlay: number, path: Int32Array, value: number): void
  begin(): void
  commit(): void
  rollBack(): void
  size(overlay: number): number
  holds(overlay: number, path: Int32Array): boolean
  values(overlay: number, path: Int32Array): string | null
  under(overlay: number, prefix: Int32Array): { readonly nodes: Int32Array; readonly values: string }
  paths(overlay: number): Int32Array
  texts(overlay: number, numbering: NativeNumbering): { readonly positions: Int32Array; readonly texts: string[] }
  overlayValues(overlay: number, numbering: NativeNumbering, key: string): Promise<NativeOverlayValues>
  copy(from: NativeHeld, overlay: number, into: number, nodes: Int32Array): void
  // Loaded values as set values, of subjects it does not hold yet: `pull` one subject's, whether it
  // did; `holdLoaded` every subject's, how many; `copyLoaded` those of subjects `from` does not
  // hold in `fromOverlay` as `into`'s, each node as `nodes` maps it.
  pull(loaded: NativeLoaded, loadedOverlay: number, overlay: number, path: Int32Array): boolean
  holdLoaded(loaded: NativeLoaded, loadedOverlay: number, overlay: number): number
  copyLoaded(
    from: NativeHeld,
    loaded: NativeLoaded,
    loadedOverlay: number,
    fromOverlay: number | null,
    into: number,
    nodes: Int32Array,
  ): void
  // The micrograph, with `loaded`'s values where none set stand for them; `overlays` pairs each
  // written overlay with its index in `loaded`'s.
  write(loaded: NativeLoaded | null, overlays: number[]): Promise<NativeText>
}

export type NativeLoadOptions = {
  readonly treeBudget?: number
  readonly itemBudget?: number
}

export type NativeLoadedOverlay = {
  readonly key: string
  readonly name: string
  readonly subject: string
  readonly repeatable: boolean
  readonly registered: boolean
  // Index in the declaration block; none for a built-in.
  readonly declaration?: number
  // Subjects holding a value of it.
  readonly valued: number
}

// In the order the read gave keys. `declaration`: the first index in the block of an equal
// declaration, none for a built-in; `read`: the index the first record naming it gave.
export type NativeLoadedOwner = {
  readonly key: string
  readonly name: string
  readonly registered: boolean
  readonly declaration?: number
  readonly read?: number
}

// A declaration record's members as JSON objects' text: the block's keys' by name, others' by key.
export type NativeDeclarationMembers = { readonly at: number; readonly known: string; readonly unknown: string }

// An overlay's values as `NativeEngine.overlayValuesOf` takes them; `texts` gives each value's
// canonical text and its subject's positions, one after another.
export type NativeOverlayValues = { texts(): { readonly positions: Int32Array; readonly texts: string[] } }

// Overlays by their index in `overlays`, subjects by their path of nodes. `overlays`, `owners`,
// `declarations` and `unknown` (what it read around, E3) never change; `refuseUnknown` refuses
// with `record:<rule>` a rewrite that would drop it (E8). The others refuse with `error:` once the
// store drops nodes they were read for, and with `budget:treeBudget` past the tree budget a lookup
// lists trees for; `treeReads` counts what loading and lookups read. `overlayValues` gives way to
// `held`'s values in `heldOverlay`, which follow.
export type NativeLoaded = {
  close(): void
  overlays(): NativeLoadedOverlay[]
  owners(): NativeLoadedOwner[]
  declarations(): NativeDeclarationMembers[]
  unknown(): NativeUnknown[]
  refuseUnknown(): void
  treeReads(): number
  size(overlay: number): number
  holds(overlay: number, path: Int32Array): boolean
  values(overlay: number, path: Int32Array): string | null
  under(overlay: number, prefix: Int32Array): { readonly nodes: Int32Array; readonly values: string }
  paths(overlay: number): Promise<Int32Array>
  overlayValues(
    overlay: number,
    numbering: NativeNumbering,
    held: NativeHeld,
    heldOverlay: number | null,
  ): Promise<NativeOverlayValues>
}

// A micrograph's text in pieces of `size` UTF-16 code units, one fewer where a surrogate pair would
// straddle the end; null past the end. Refuses with `error:` once the store drops nodes it wrote.
export type NativeText = { next(size: number): Promise<string | null>; close(): void }

// A macrograph's text, read as `NativeText` is. Refuses with `error:` once the values it writes change.
export type NativeMacrograph = NativeText & {
  // The dependencies read to find the subjects of its values.
  treeReads(): number
  // Its own members' names, in order.
  members(): string[]
  // How many elements its member `name` lists; null for no list.
  length(name: string): number | null
  // Its member `name`, or that member's element `at`, as `JSON.stringify` writes it; null for none.
  json(name: string, at: number | null): Promise<string | null>
}

export type GraphQueryNative = {
  version(): string
  queryRules(): string[]
  // Compiles a spec's JSON text, refusing duplicate names and numbers beyond binary64; refusals
  // start `spec:` and a newline.
  NativeSpec: new (spec: string) => NativeSpec
  NativeStore: new (spec: NativeSpec) => NativeStore
  NativeEngine: new (
    spec: NativeSpec,
    document: Uint8Array,
    hasOverlays: boolean,
    unresolvedOverlays: string[],
    unresolvedKinds: Record<string, string>,
  ) => NativeEngine
  // As `NativeEngine`'s constructor, read off the JS thread.
  engineOf(
    spec: NativeSpec,
    document: Uint8Array,
    hasOverlays: boolean,
    unresolvedOverlays: string[],
    unresolvedKinds: Record<string, string>,
  ): Promise<NativeEngine>
  // How many threads run calls at once, for the whole process; one per CPU unless set. Calls
  // waiting take threads added at once; a thread past the number ends once its call does. Throws
  // `InvalidArg` for a number that is not a whole number from 1.
  setEngineThreads(threads: number): void
  engineThreads(): NativeEngineThreads
  // The most bytes the whole process's engine draws at once: what its stores, documents and
  // engines hold, and every run, kept cache entry, build step and import; no limit unless set.
  // A run short of it fails `memory`; a build step, import or engine, `budget:engineMemory`.
  // Throws `type:` for a negative number or NaN.
  setEngineMemoryLimit(bytes: number): void
  engineMemory(): NativeEngineMemory
  // `graphCoreProblems` on a document's JSON text, read off the main thread. Throws `text:` for
  // text that is no JSON, has an I-JSON break or nests past `GRAPH_MAX_DEPTH`.
  coreProblemsOf(spec: NativeSpec, document: Uint8Array): Promise<NativeProblem[]>
  // A document's node records as read, each target its position; refuses the first record a
  // reader refuses.
  recordsOf(spec: NativeSpec, document: Uint8Array): Promise<NativeDocumentRecords>
  // Declarations as `[name, { context, value? | values, written? }]` and `[name, { value }]` pairs' JSON text.
  NativeFactWriter: new (declarations: string) => NativeFactWriter
  readFactDocument(bytes: Uint8Array): Promise<NativeFactDocument>
  composeFactDocuments(documents: NativeFactDocument[]): Promise<NativeFactDocument>
  // `options`: `{ budget?, timeLimitMs?, memoryLimit? }`' JSON text.
  factFormBreaks(document: NativeFactDocument, options: string): Promise<NativeFormBreak[]>
  // As `factFormBreaks` takes `options`. Throws `record:<rule>` for a BOM it refuses.
  factCycloneDX(document: NativeFactDocument, graph: number, options: string): Promise<NativeCycloneDXBom[]>
  // `predicates`: a client's declarations as `[name, entry]` pairs' JSON text, or else the
  // document's; `marks`: a query of one column of dependencies the host could not resolve.
  factEngineOf(document: NativeFactDocument, predicates: string | undefined, marks?: string): Promise<NativeFactEngine>
  NativeLockfileWorkspace: new (flags: number) => NativeLockfileWorkspace
  // Flag bits in the order `flags` lists the spec's lockfileForm flags.
  NativeLockfileWriter: new (store: NativeStore, flags: string[]) => NativeLockfileWriter
  // A producer's one workspace of one member whose package it is, with one group named `group`.
  singleMemberGraphOf(store: NativeStore, producer: number, group: string, flags: string[]): Promise<NativeSingleMember>
  // The spec's extensions past its own rules, as `coreProblemsOf` reads the text; a document that
  // breaks those gets their breaks alone.
  extensionProblemsOf(spec: NativeSpec, document: Uint8Array, overlays: NativeOverlayPaths[]): Promise<NativeValidation>
  // A registry as a declaration block's JSON text (§8 Records), its records by their members'
  // names, and the overlays writers leave out. Throws `error:` for one the spec refuses.
  NativeRegistry: new (spec: NativeSpec, declarations: string, unwritten: string[]) => NativeRegistry
  // Throws `error:` for registries of another spec than the store's, or an overlay declared
  // where its shared type is built in, or the reverse.
  NativeHeld: new (store: NativeStore, registry: NativeRegistry, builtIns: NativeRegistry) => NativeHeld
  // Every rule's breaks in a document's JSON text, as `coreProblemsOf` reads it: the spec's own
  // alone where they break, else its overlays' and, with `lockfileForm`, its extensions'. Throws
  // `budget:<budget>` with the limit past a host budget, and refuses as `documentOverlaysOf` does.
  validateOf(
    spec: NativeSpec,
    document: Uint8Array,
    registry: NativeRegistry,
    builtIns: NativeRegistry,
    options: NativeValidateOptions,
  ): Promise<NativeValidation>
  // The overlays a document's JSON text has records of. Throws `text:` for text I-JSON refuses,
  // `record:<rule>` for a broken header or layout, `overlay:<rule>` with the overlay's name and
  // detail as a JSON pair, and, at once, `error:` for registries of another spec.
  documentOverlaysOf(
    spec: NativeSpec,
    document: Uint8Array,
    registry: NativeRegistry,
    builtIns: NativeRegistry,
  ): Promise<NativeDocumentOverlays>
  // For the first `size` nodes of `store`, which loaded them from the document and has not
  // changed since. Refuses as `documentOverlaysOf` does, and with `budget:<budget>` and the
  // limit past a host budget.
  loadOverlaysOf(
    store: NativeStore,
    size: number,
    document: Uint8Array,
    registry: NativeRegistry,
    builtIns: NativeRegistry,
    options: NativeLoadOptions,
  ): Promise<NativeLoaded>
  // The macrograph of the values held and their store (§3a), with `loaded`'s values where none
  // held stand for them, reading at most `treeLimit` dependencies to find subjects. `overlays`
  // pairs as `NativeHeld.write` takes them. Refuses as that does, with `budget:treeBudget` and
  // the limit past it, and with `error:` for an overlay named as another's namespace.
  macrographOf(
    held: NativeHeld,
    loaded: NativeLoaded | null,
    overlays: number[],
    treeLimit: number | null,
  ): Promise<NativeMacrograph>
  // A document's text, refused with `text:` unless I-JSON or, for a micrograph, JSON. A
  // micrograph's is kept if `keep`; a macrograph is read into a graph and its values, reading at
  // most `treeLimit` dependencies to compare it with the macrograph they write. Refuses with
  // `macrograph:<rule>`, and as `NativeHeld.write` and a store's commit do. Holds a piece of the
  // text at a time and, if `keep`, all of it until its object names an encoding.
  textReader(
    spec: NativeSpec,
    registry: NativeRegistry,
    builtIns: NativeRegistry,
    dropUnknown: boolean,
    treeLimit: number | null,
    keep: boolean,
  ): NativeTextReader
  // A JSON value's text laid out as a macrograph is; throws `type:` past `GRAPH_MAX_DEPTH`.
  layOutMacrographText(text: string): string
}

// A set or universe of a native answer, by its index in the run's handles.
type NativeHandle = { readonly handle: number }

export type NativeSubjectSet = NativeHandle & { readonly kind: string; readonly complemented: boolean }

export type NativeUniverseRef = NativeHandle & { readonly key: string; readonly kind: number }

export type NativeQueryValue =
  | {
      readonly sort: 'nodes'
      readonly nodes: readonly number[]
      readonly complemented?: true
      readonly universe?: NativeUniverseRef
      readonly within?: string
    }
  | { readonly sort: 'subjects'; readonly set: NativeSubjectSet }
  | {
      readonly sort: 'occurrences'
      readonly occurrences: Omit<GraphOccurrences, 'reached'> & {
        readonly reached: NativeSubjectSet
      }
    }
  | Extract<
      GraphQueryValue,
      {
        readonly sort:
          | 'rewrites'
          | 'count'
          | 'depth'
          | 'dominators'
          | 'shortest'
          | 'all'
          | 'reaches'
          | 'graph'
          | 'components'
          | 'why'
          | 'dropped'
          | 'variants'
          | 'countBy'
          | 'introducedBy'
          | 'explain'
      }
    >

export type NativeQueryChunk = { readonly chunk: 'items'; readonly value: NativeQueryValue } | GraphQueryEnd
