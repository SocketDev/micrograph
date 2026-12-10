import { canonicalJson, compareCodeUnits } from '../util/canonical-json.js'
import {
  RECORD_BODY,
  RECORD_SCOPED,
  classifyGraphRecords,
} from '../format/core-rules.js'
import { RICH_SBOM_SPEC, isObject, isPosition } from '../format/document.js'
import { rebindGraphOverlays } from '../graph/graph-rebind.js'
import { FixedListIndex } from '../util/int-list-index.js'
import {
  GraphOverlayError,
  graphOverlayBodyText,
  graphOverlayRecordText,
  layOutGraphOverlay,
  layOutGraphOverlayTexts,
  readGraphOverlay,
} from './overlay-forms.js'
import {
  defineGraphOverlayRegistry,
  graphOverlayNames,
  graphReferencedSpec,
  graphScopedSpec,
  isGraphBodySpec,
  isGraphOverlayName,
} from './overlay-registry.js'
import {
  RichSBOMRecordError,
  RichSBOMStore,
  documentChunks,
  richSBOMRecordOf,
  richSBOMRecordRule,
} from '../store/store.js'
import {
  GraphSubjectIndex,
  GraphTreeMeter,
  forEachGraphSubject,
  graphSubjectGraph,
} from './subject-index.js'
import { shouldYieldEventLoop, yieldEventLoop } from '../util/yield.js'

import type {
  RichSBOM,
  RichSBOMOverlayBody,
  RichSBOMOverlayRecord,
} from '../format/document.js'
import type { GraphRebound } from '../graph/graph-rebind.js'
import type { GraphRecord } from '../graph/graph-records.js'
import type { GraphMatch, GraphSpec, GraphWalk } from '../graph/graph-spec.js'
import type {
  GraphOverlayForm,
  GraphOverlayReading,
  GraphOverlayRule,
} from './overlay-forms.js'
import type {
  GraphBodySpec,
  GraphOverlayName,
  GraphOverlayRegistry,
  GraphOverlaySpec,
  RichSBOMRegistry,
} from './overlay-registry.js'
import type { GraphSubjectGraph } from './subject-index.js'

const SPEC = RICH_SBOM_SPEC

/** Where each node of a store falls in the document it writes. */
export type GraphOverlayNumbering = {
  readonly end: number
  nodeAt(position: number): number | undefined
  node(position: number): number
  position(node: number): number
  positionsOf(nodes: readonly number[], positions: number[]): boolean
  tableOf(kind: number): readonly number[]
}

/** The nodes overlays name, as a store of any spec holds them. */
export type GraphOverlayStore = {
  readonly spec: GraphSpec
  readonly size: number
  kindOf(node: number): string
  kindIndexOf(node: number): number
  targetsOf(node: number, slot: number): ArrayLike<number>
  numbering(): Promise<GraphOverlayNumbering>
  /** The numbering of the document read, until the store changes. */
  documentNumbering(): Promise<GraphOverlayNumbering>
  records(): AsyncIterable<string>
  refuse(rule: string, message: string): never
}

/** An overlay record as written, its members named by the spec. */
export type GraphOverlayRecord = Readonly<Record<string, unknown>>

function subjectKinds(spec: GraphSpec, subject: string): readonly string[] {
  const found = spec.subjects.get(subject)
  if (!found) {
    throw new Error(`The spec has no subject kind ${subject}`)
  }
  return found.kinds
}

export function documentSubjectGraph(
  doc: readonly unknown[],
  nodes: readonly (GraphRecord | undefined)[] = doc.map((record, at) =>
    richSBOMRecordOf(record, at),
  ),
): GraphSubjectGraph {
  return graphSubjectGraph(SPEC, nodes)
}

/** Numbered as `chunks` would write it, without writing it. */
export function storeSubjectGraph(
  store: Pick<GraphOverlayStore, 'spec' | 'kindIndexOf' | 'targetsOf'>,
  numbering: Pick<GraphOverlayNumbering, 'end' | 'nodeAt' | 'position' | 'tableOf'>,
): GraphSubjectGraph {
  const node = (position: number) => {
    const found = numbering.nodeAt(position)
    if (found === undefined) {
      throw new Error(`The store numbers no node at ${position}`)
    }
    return found
  }
  const blocks = store.spec.kinds.map(kind =>
    numbering.tableOf(kind.index).map(found => numbering.position(found)),
  )
  const lists = store.spec.kinds.map(kind =>
    kind.roles.map(() => new Map<number, number[]>()),
  )
  const rewrites = new Map<string, Map<number, ReadonlyMap<number, number>>>()
  const one = (of: number, slot: number) => {
    const target = store.targetsOf(of, slot)[0]
    if (target === undefined) {
      throw new Error(`Node ${of} has no edge in slot ${slot}`)
    }
    return target
  }
  return {
    size: numbering.end,
    block: kind => blocks[kind] ?? [],
    kindOf: position => {
      const found = numbering.nodeAt(position)
      return found === undefined ? -1 : store.kindIndexOf(found)
    },
    targets: (position, slot) => {
      const of = node(position)
      const kind = store.kindIndexOf(of)
      const memo = lists[kind]?.[slot]
      let found = memo?.get(position)
      if (!found) {
        found = Array.from(store.targetsOf(of, slot), target =>
          numbering.position(target),
        )
        if (store.spec.kinds[kind]?.arities[slot] === 'set') {
          found.sort((x, y) => x - y)
        }
        memo?.set(position, found)
      }
      return found
    },
    rewrites: (position, { name, rewrite }) => {
      let byPosition = rewrites.get(name)
      if (!byPosition) {
        byPosition = new Map()
        rewrites.set(name, byPosition)
      }
      let found = byPosition.get(position)
      if (!found) {
        found = new Map(
          rewrite
            ? Array.from(
                store.targetsOf(node(position), rewrite.slot),
                pair => [
                  numbering.position(one(pair, rewrite.from)),
                  numbering.position(one(pair, rewrite.to)),
                ],
              )
            : [],
        )
        byPosition.set(position, found)
      }
      return found
    },
  }
}

export {
  GraphOverlayError,
  GraphOverlayError as RichSBOMOverlayError,
  type GraphOverlayRule,
  type GraphOverlayRule as RichSBOMOverlayRule,
} from './overlay-forms.js'

export type GraphOverlayBodies = ReadonlyMap<
  number,
  { readonly name: string; readonly value: unknown }
>

export function richSBOMOverlayRecords(doc: readonly unknown[]): {
  scoped: Map<string, Record<string, unknown>[]>
  bodies: GraphOverlayBodies
} {
  return graphOverlayRecords(SPEC, doc, (rule, message) => {
    throw new RichSBOMRecordError(richSBOMRecordRule(rule), message)
  })
}

export function graphOverlayRecords(
  spec: GraphSpec,
  doc: readonly unknown[],
  refuse: (rule: string, message: string) => never,
): {
  scoped: Map<string, Record<string, unknown>[]>
  bodies: GraphOverlayBodies
} {
  const scoped = new Map<string, Record<string, unknown>[]>()
  const bodies = new Map<number, { name: string; value: unknown }>()
  const { codes, outOfBlock } = classifyGraphRecords(doc, spec)
  const late = new Set(outOfBlock.map(({ at }) => at))
  for (const [at, record] of doc.entries()) {
    const code = codes[at]
    const kind =
      code === RECORD_BODY ? 'body' : code === RECORD_SCOPED ? 'scoped' : ''
    if (!kind || !isObject(record)) {
      continue
    }
    const name = record['name']
    if (typeof name !== 'string') {
      throw new GraphOverlayError('O1', '', `record ${at} has no name`)
    }
    if (kind === 'scoped') {
      const records = scoped.get(name)
      if (records) {
        records.push(record)
      } else {
        scoped.set(name, [record])
      }
    } else if (late.has(at)) {
      refuse(
        spec.rules.blocks,
        `${spec.rules.blocks}: record ${at}, a body, follows a scoped overlay`,
      )
    } else if ('subjects' in record) {
      throw new GraphOverlayError(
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

export type GraphRegisteredOverlay<Name extends string = string> = {
  readonly name: Name
  readonly records: readonly Record<string, unknown>[]
  readonly spec: GraphOverlaySpec<unknown>
  readonly bodySpec: GraphBodySpec<unknown> | undefined
}

type Registered<Values> = GraphRegisteredOverlay<GraphOverlayName<Values>>

/** Records of a body's name are O1. */
export function registeredGraphOverlays<Values>(
  registry: GraphOverlayRegistry<Values>,
  scoped: ReadonlyMap<string, readonly Record<string, unknown>[]>,
): (Registered<Values> | GraphOverlayError)[] {
  const found: (Registered<Values> | GraphOverlayError)[] = []
  for (const [name, records] of scoped) {
    if (!isGraphOverlayName(registry, name)) {
      continue
    }
    const spec = registry[name]
    if (isGraphBodySpec(spec)) {
      found.push(
        new GraphOverlayError('O1', name, 'holds bodies, but has a scope'),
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
          : graphReferencedSpec(registry, name, references),
    })
  }
  return found
}

export function graphOverlayValueCheck(
  { name, spec, bodySpec }: Omit<GraphRegisteredOverlay, 'records'>,
  bodies: GraphOverlayBodies,
): (raw: unknown) => unknown[] | GraphOverlayError {
  const { references, repeatable } = spec
  const refused = (rule: GraphOverlayRule, detail: string) =>
    new GraphOverlayError(rule, name, detail)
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

type ReadScope = {
  scope: number[]
  subjects: number
  reading: GraphOverlayReading
}

type Scope = ReadScope & { count: number; reached: boolean }

type OverlayValues = { path: number[]; value: unknown }[]

type Walked = {
  scopes: Map<string, Scope>
  deepest: number
  found: OverlayValues
}

// One walk per subject kind serves every overlay; one whose records do not
// fit the walk gives its error in place of values.
export function richSBOMOverlayValues(
  graph: GraphSubjectGraph,
  overlays: readonly Omit<GraphRegisteredOverlay, 'bodySpec'>[],
): Promise<(OverlayValues | GraphOverlayError)[]> {
  return graphOverlayValues(SPEC, graph, overlays)
}

export async function graphOverlayValues(
  graphSpec: GraphSpec,
  graph: GraphSubjectGraph,
  overlays: readonly Omit<GraphRegisteredOverlay, 'bodySpec'>[],
): Promise<(OverlayValues | GraphOverlayError)[]> {
  const walks: (Walked | GraphOverlayError)[] = []
  const bySubject = new Map<string, Walked[]>()
  for (const { name, records, spec } of overlays) {
    const read = await scopesOf(
      name,
      subjectKinds(graphSpec, spec.subject).length,
      records,
    )
    if (read instanceof GraphOverlayError) {
      walks.push(read)
      continue
    }
    const scopes = new Map<string, Scope>()
    for (const [key, scope] of read) {
      scopes.set(key, { ...scope, count: 0, reached: false })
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
    await forEachGraphSubject(graphSpec, graph, subject, path => {
      const prefixes = keys.of(path, Math.min(deepest, path.length))
      for (const walk of ofSubject) {
        const depth = Math.min(walk.deepest, path.length)
        for (let length = 0; length <= depth; length++) {
          const scope = walk.scopes.get(prefixes[length] ?? '')
          if (scope) {
            scope.reached = true
            const { listed, indexAt } = scope.reading
            const k = indexAt(scope.count++)
            if (k >= 0) {
              walk.found.push({ path: [...path], value: listed[k] })
            }
            break
          }
        }
      }
    })
  }
  return walks.map((walk, at) => {
    if (walk instanceof GraphOverlayError) {
      return walk
    }
    const name = overlays[at]?.name ?? ''
    for (const [key, { reached, count, subjects }] of walk.scopes) {
      const refused = scopeCountError(name, key, reached ? count : 0, subjects)
      if (refused) {
        return refused
      }
    }
    return walk.found
  })
}

function scopeCountError(
  name: string,
  key: string,
  count: number | undefined,
  subjects: number,
): GraphOverlayError | undefined {
  if (!count) {
    return new GraphOverlayError(
      'O1',
      name,
      `has scope [${key}], over no subject of its kind`,
    )
  }
  if (count !== subjects) {
    return new GraphOverlayError(
      'O2',
      name,
      `has ${subjects} subjects where scope [${key}] has ${count}`,
    )
  }
  return undefined
}

async function scopesOf(
  name: string,
  depth: number,
  records: readonly Record<string, unknown>[],
): Promise<Map<string, ReadScope> | GraphOverlayError> {
  const scopes = new Map<string, ReadScope>()
  for (const record of records) {
    const { scope, subjects } = record
    if (
      !Array.isArray(scope) ||
      scope.length > depth ||
      !scope.every(isPosition)
    ) {
      return new GraphOverlayError('O1', name, 'has no scope')
    }
    const positions: number[] = scope
    const key = positions.join(',')
    if (scopes.has(key)) {
      return new GraphOverlayError(
        'O1',
        name,
        `has two records of scope [${key}]`,
      )
    }
    if (!isPosition(subjects)) {
      return new GraphOverlayError('O2', name, 'has no subject count')
    }
    try {
      const reading = await readGraphOverlay(name, record, subjects)
      scopes.set(key, { scope: [...positions], subjects, reading })
    } catch (error) {
      if (error instanceof GraphOverlayError) {
        return error
      }
      throw error
    }
  }
  for (const key of scopes.keys()) {
    const positions = key === '' ? [] : key.split(',')
    for (let length = 0; length < positions.length; length++) {
      if (scopes.has(positions.slice(0, length).join(','))) {
        return new GraphOverlayError(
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

type Entries = Iterable<readonly [string, unknown]>

type EntryList = readonly (readonly [string, unknown])[]

function firstEntry(entries: Entries | undefined) {
  for (const entry of entries ?? []) {
    return entry
  }
  return undefined
}

type LoadedRecord = {
  readonly scope: readonly number[]
  readonly reading: GraphOverlayReading
  // The builder writes one record per parent scope, so most lookups need
  // only this index.
  children?: ReadonlyMap<number, number>
  readonly entries: readonly (EntryList | undefined)[]
}

// A loaded overlay in its records' forms. A subject the host adds to moves to
// the held values; `pulled` counts those.
type Loaded = {
  readonly kind: string
  readonly records: readonly LoadedRecord[]
  readonly scopes: ScopeTrie
  readonly valued: number
  pulled: number
  // The record last read, which lookups in walk order read again.
  last?: LoadedRecord
  // A subject path's positions, for each lookup, which never yields, to
  // write over.
  readonly positions: number[]
}

type ScopeTrie = {
  record?: LoadedRecord
  readonly below: Map<number, ScopeTrie>
}

// The node of the record whose scope `positions` starts with, else the node
// `positions` ends at.
function scopeAt(
  trie: ScopeTrie,
  positions: readonly number[],
): ScopeTrie | undefined {
  let node: ScopeTrie | undefined = trie
  for (const position of positions) {
    if (!node || node.record) {
      break
    }
    node = node.below.get(position)
  }
  return node
}

function startsWith(path: readonly number[], prefix: readonly number[]) {
  for (let level = 0; level < prefix.length; level++) {
    if (path[level] !== prefix[level]) {
      return false
    }
  }
  return true
}

type LoadedDocument<Values> = {
  readonly index: GraphSubjectIndex
  readonly numbering: GraphOverlayNumbering
  readonly overlays: Map<GraphOverlayName<Values>, Loaded>
}

type Body = { name: string; text: string; value: unknown }

type Layout = {
  name: string
  scope: number[]
  texts: (string | undefined)[]
  valueOf: Map<string, unknown>
}

export type GraphOverlayLoadOptions =
  | {
      /**
       * The most dependencies the loader may read to list the document's
       * distinct trees (`GraphTreeMeter`), past which it throws a
       * `GraphBudgetError`. A host limit, not a rule of the format.
       */
      treeBudget?: number
      meter?: never
    }
  | {
      /** The host's meter, charged in place of one of the loader's own. */
      meter: GraphTreeMeter
      treeBudget?: never
    }

export class GraphOverlays<S extends GraphOverlayStore, Values> {
  private readonly values = new Map<GraphOverlayName<Values>, HeldValues>()
  private loaded: LoadedDocument<Values> | undefined
  private readonly scopeIndex = new Map<
    GraphOverlayName<Values>,
    ScopeIndex
  >()
  // Bumped by every value added, so an index built across yields is not
  // kept once a value it missed arrives.
  private generation = 0
  // One string per body text, so subjects sharing a body compare by identity
  // rather than by every character.
  private readonly bodyTexts = new Map<string, string>()

  constructor(
    readonly store: S,
    readonly registry: GraphOverlayRegistry<Values>,
  ) {
    defineGraphOverlayRegistry(registry)
  }

  /**
   * Reads a document's overlays for the nodes `store` loaded from it. Skips
   * records of names the registry lacks, and throws for the first record the
   * overlay checks refuse. Keeps each record in its form, so its cost follows
   * the document and its distinct trees, not its subjects.
   */
  static async read<S extends GraphOverlayStore, Values>(
    store: S,
    doc: readonly unknown[],
    registry: GraphOverlayRegistry<Values>,
    options: GraphOverlayLoadOptions = {},
  ): Promise<GraphOverlays<S, Values>> {
    const overlays = new GraphOverlays(store, registry)
    await overlays.readDocument(doc, options)
    return overlays
  }

  protected async readDocument(
    doc: readonly unknown[],
    { treeBudget, meter }: GraphOverlayLoadOptions,
  ): Promise<void> {
    const numbering = await this.store.documentNumbering()
    const { registry, store } = this
    const { scoped, bodies } = graphOverlayRecords(store.spec, doc, (rule, message) =>
      store.refuse(rule, message),
    )
    const index = new GraphSubjectIndex(
      storeSubjectGraph(store, numbering),
      meter ?? new GraphTreeMeter(treeBudget),
      store.spec,
    )
    const loaded = new Map<GraphOverlayName<Values>, Loaded>()
    // Subjects referencing one body share its value, so its text too.
    const textOfBody = new Map<unknown, string>()
    for (const overlay of registeredGraphOverlays(registry, scoped)) {
      if (overlay instanceof GraphOverlayError) {
        throw overlay
      }
      loaded.set(
        overlay.name,
        await this.loadOverlay(overlay, bodies, index, textOfBody),
      )
    }
    this.loaded = { index, numbering, overlays: loaded }
  }

  private async loadOverlay(
    overlay: Registered<Values>,
    bodies: GraphOverlayBodies,
    index: GraphSubjectIndex,
    textOfBody: Map<unknown, string>,
  ): Promise<Loaded> {
    const { name, spec, records } = overlay
    const kind = spec.subject
    const scopes = await scopesOf(
      name,
      subjectKinds(this.store.spec, kind).length,
      records,
    )
    if (scopes instanceof GraphOverlayError) {
      throw scopes
    }
    for (const [key, { scope, subjects }] of scopes) {
      const refused = scopeCountError(
        name,
        key,
        await index.count(kind, scope),
        subjects,
      )
      if (refused) {
        throw refused
      }
    }
    const ranked = [...scopes.values()].map(read => ({
      read,
      ranks: index.ranks(kind, read.scope),
    }))
    ranked.sort(({ ranks: x }, { ranks: y }) => {
      for (let at = 0; at < x.length && at < y.length; at++) {
        const order = (x[at] ?? 0) - (y[at] ?? 0)
        if (order) {
          return order
        }
      }
      return 0
    })
    const check = graphOverlayValueCheck(overlay, bodies)
    const textOf = (element: unknown) => {
      if (spec.references === undefined) {
        return canonicalJson(element)
      }
      let text = textOfBody.get(element)
      if (text === undefined) {
        text = this.heldText(spec.references, canonicalJson(element))
        textOfBody.set(element, text)
      }
      return text
    }
    const loaded: LoadedRecord[] = []
    const scopeTrie: ScopeTrie = { below: new Map() }
    let valued = 0
    for (const { read } of ranked) {
      const { scope, reading } = read
      const entries: (EntryList | undefined)[] = Array(
        reading.listed.length,
      ).fill(undefined)
      for (const k of reading.used) {
        if (shouldYieldEventLoop()) {
          await yieldEventLoop()
        }
        const checked = check(reading.listed[k])
        if (checked instanceof GraphOverlayError) {
          throw checked
        }
        const listed = checked.map(
          element => [textOf(element), element] as const,
        )
        // Equal bodies at two positions are one value.
        entries[k] =
          spec.references !== undefined && spec.repeatable
            ? [...new Map(listed)]
            : listed
      }
      const record = { scope, reading, entries }
      loaded.push(record)
      let node = scopeTrie
      for (const position of scope) {
        let below = node.below.get(position)
        if (!below) {
          below = { below: new Map() }
          node.below.set(position, below)
        }
        node = below
      }
      node.record = record
      valued += reading.valued
    }
    return {
      kind,
      records: loaded,
      scopes: scopeTrie,
      valued,
      pulled: 0,
      positions: Array(subjectKinds(this.store.spec, kind).length).fill(0),
    }
  }

  get names(): GraphOverlayName<Values>[] {
    return graphOverlayNames(this.registry).filter(
      name => this.size(name) > 0,
    )
  }

  get writtenNames(): GraphOverlayName<Values>[] {
    return this.names.filter(name => {
      const spec = this.registry[name]
      return isGraphBodySpec(spec) || spec.written !== false
    })
  }

  size(name: GraphOverlayName<Values>): number {
    const overlay = this.loaded?.overlays.get(name)
    return (
      (this.values.get(name)?.paths.size ?? 0) +
      (overlay ? overlay.valued - overlay.pulled : 0)
    )
  }

  /** Keeps `value` itself, so the host must not change it afterwards. */
  set<Name extends GraphOverlayName<Values>>(
    name: Name,
    path: readonly number[],
    value: Values[Name],
  ): void {
    this.state(name, path, value)
  }

  /** Changes whenever a value is added. */
  get revision(): number {
    return this.generation
  }

  get<Name extends GraphOverlayName<Values>>(
    name: Name,
    path: readonly number[],
  ): Values[Name] | undefined {
    const held = this.values.get(name)
    const id = held?.paths.find(path) ?? -1
    return this.one(
      name,
      id >= 0 ? held?.values[id] : this.loadedAt(name, path)?.[0]?.[1],
    )
  }

  all<Name extends GraphOverlayName<Values>>(
    name: Name,
    path: readonly number[],
  ): Values[Name][] {
    return this.every(name, this.entriesAt(name, path))
  }

  private entriesAt(
    name: GraphOverlayName<Values>,
    path: readonly number[],
  ): Entries | undefined {
    const held = this.values.get(name)
    const id = held?.paths.find(path) ?? -1
    return held && id >= 0 ? heldEntries(held, id) : this.loadedAt(name, path)
  }

  private loadedAt(
    name: GraphOverlayName<Values>,
    path: readonly number[],
  ): EntryList | undefined {
    const loaded = this.loaded
    const overlay = loaded?.overlays.get(name)
    if (
      !loaded ||
      !overlay ||
      path.length !== subjectKinds(this.store.spec, overlay.kind).length
    ) {
      return undefined
    }
    const { positions } = overlay
    if (!loaded.numbering.positionsOf(path, positions)) {
      return undefined
    }
    let record = overlay.last
    if (!record || !startsWith(positions, record.scope)) {
      record = scopeAt(overlay.scopes, positions)?.record
      if (!record) {
        return undefined
      }
      overlay.last = record
    }
    let offset: number
    if (record.scope.length + 1 === positions.length) {
      record.children ??= loaded.index.childIndex(overlay.kind, record.scope)
      offset = record.children.get(positions[record.scope.length] ?? -1) ?? -1
    } else {
      offset = loaded.index.offset(overlay.kind, record.scope, positions)
    }
    return record.entries[offset < 0 ? -1 : record.reading.indexAt(offset)]
  }

  private one<Name extends GraphOverlayName<Values>>(
    name: Name,
    value: unknown,
  ): Values[Name] | undefined {
    const spec = this.registry[name]
    if (isGraphBodySpec(spec) || spec.repeatable || value === undefined) {
      return undefined
    }
    if (!spec.isValue(value)) {
      throw new Error(`Overlay ${name} holds a value its spec refuses`)
    }
    return value
  }

  private every<Name extends GraphOverlayName<Values>>(
    name: Name,
    entries: Entries | undefined,
  ): Values[Name][] {
    const spec = this.registry[name]
    if (!entries || isGraphBodySpec(spec) || !spec.repeatable) {
      return []
    }
    return [...entries]
      .sort(([x], [y]) => compareCodeUnits(x, y))
      .map(([, value]) => {
        if (!spec.isValue(value)) {
          throw new Error(`Overlay ${name} holds a value its spec refuses`)
        }
        return value
      })
  }

  private answer<Name extends GraphOverlayName<Values>>(
    name: Name,
    entries: Entries | undefined,
  ): Values[Name][] {
    const spec = this.registry[name]
    if (!isGraphBodySpec(spec) && spec.repeatable) {
      return this.every(name, entries)
    }
    const one = this.one(name, firstEntry(entries)?.[1])
    return one === undefined ? [] : [one]
  }

  async under<Name extends GraphOverlayName<Values>>(
    name: Name,
    prefix: readonly number[],
  ): Promise<Map<number, Values[Name][]>> {
    const found = new Map<number, Values[Name][]>()
    await this.underLoaded(name, prefix, found)
    const held = this.values.get(name)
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
    const width = held.paths.width
    for (const id of index.ids[index.scopes.find(prefix)] ?? []) {
      found.set(
        held.paths.at(id, width - 1),
        this.answer(name, heldEntries(held, id)),
      )
    }
    return found
  }

  private async underLoaded<Name extends GraphOverlayName<Values>>(
    name: Name,
    prefix: readonly number[],
    found: Map<number, Values[Name][]>,
  ): Promise<void> {
    const loaded = this.loaded
    const overlay = loaded?.overlays.get(name)
    if (
      !loaded ||
      !overlay ||
      prefix.length + 1 !== subjectKinds(this.store.spec, overlay.kind).length
    ) {
      return
    }
    const { index, numbering } = loaded
    const positions: number[] = []
    if (!numbering.positionsOf(prefix, positions)) {
      return
    }
    const node = scopeAt(overlay.scopes, positions)
    const covering = node?.record
    if (!covering) {
      for (const [last, { record }] of node?.below ?? []) {
        const entries = record?.entries[record.reading.indexAt(0)]
        if (entries) {
          found.set(numbering.node(last), this.answer(name, entries))
        }
      }
      return
    }
    const base = index.offset(overlay.kind, covering.scope, positions)
    if (base < 0) {
      return
    }
    for (const [at, child] of index
      .children(overlay.kind, positions)
      .entries()) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const k = covering.reading.indexAt(base + at)
      if (k >= 0) {
        found.set(numbering.node(child), this.answer(name, covering.entries[k]))
      }
    }
  }

  subjectOf(name: string): string | undefined {
    if (!isGraphOverlayName(this.registry, name)) {
      return undefined
    }
    const spec = this.registry[name]
    return isGraphBodySpec(spec) ? undefined : spec.subject
  }

  /** `positions` is reused: it is valid during its visit only. */
  async forEachText(
    name: string,
    visit: (positions: readonly number[], text: string) => void,
  ): Promise<void> {
    if (
      !isGraphOverlayName(this.registry, name) ||
      this.subjectOf(name) === undefined
    ) {
      return
    }
    const numbering = await this.store.documentNumbering()
    const positions: number[] = []
    for (const [path, entries] of this.subjectEntries(name)) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      positions.length = path.length
      if (numbering.positionsOf(path, positions)) {
        for (const [text] of entries) {
          visit(positions, text)
        }
      }
    }
  }

  *subjects(name: GraphOverlayName<Values>): Generator<number[]> {
    for (const [path] of this.subjectEntries(name)) {
      yield path
    }
  }

  // Loaded subjects in walk order, then those only the host added.
  private *subjectEntries(
    name: GraphOverlayName<Values>,
  ): Generator<[number[], Entries]> {
    const held = this.values.get(name)
    const loaded = this.loaded
    const overlay = loaded?.overlays.get(name)
    if (loaded && overlay) {
      for (const { scope, reading, entries } of overlay.records) {
        for (const position of reading.positions()) {
          const path = loaded.index.pathAt(overlay.kind, scope, position)
          for (const [at, of] of path.entries()) {
            path[at] = loaded.numbering.node(of)
          }
          const id = held?.paths.find(path) ?? -1
          yield [
            path,
            held && id >= 0
              ? heldEntries(held, id)
              : (entries[reading.indexAt(position)] ?? []),
          ]
        }
      }
    }
    for (let id = 0; held && id < held.paths.size; id++) {
      const path = held.paths.list(id)
      if (!this.loadedAt(name, path)) {
        yield [path, heldEntries(held, id)]
      }
    }
  }

  copyTo(
    target: GraphOverlays<GraphOverlayStore, Values>,
    nodeOf: (node: number) => number,
  ): void {
    const checked = target.registry === this.registry
    for (const name of this.names) {
      const { references } = graphScopedSpec(this.registry, name)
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
      for (const [path, entries] of this.subjectEntries(name)) {
        const nodes = path.map(nodeOf)
        for (const [text, value] of entries) {
          const written = references === undefined ? text : textIn(text)
          target.add(name, nodes, value, written, checked)
        }
      }
    }
  }

  /** Bodies first, so every reference to one points back (W10). */
  async encode(): Promise<GraphOverlayRecord[]> {
    const { typeMember, overlayType } = this.store.spec
    const { bodies, scoped } = await this.encoded()
    return [
      ...bodies.map(({ name, value }) => ({
        [typeMember]: overlayType,
        name,
        value,
      })),
      ...scoped.map(({ name, scope, subjects, form }) => ({
        [typeMember]: overlayType,
        name,
        scope,
        subjects,
        ...form,
      })),
    ]
  }

  protected async encoded(): Promise<{
    bodies: { readonly name: string; readonly value: unknown }[]
    scoped: {
      readonly name: string
      readonly scope: number[]
      readonly subjects: number
      readonly form: GraphOverlayForm
    }[]
  }> {
    const { bodies, scoped } = await this.laidOut()
    const encoded: {
      name: string
      scope: number[]
      subjects: number
      form: GraphOverlayForm
    }[] = []
    for (const { name, scope, texts, valueOf } of scoped) {
      const form = await layOutGraphOverlay(texts, valueOf)
      if (form) {
        encoded.push({ name, scope, subjects: texts.length, form })
      }
    }
    return { bodies, scoped: encoded }
  }

  private async laidOut(): Promise<{ bodies: Body[]; scoped: Layout[] }> {
    const numbering = await this.store.numbering()
    const graph = storeSubjectGraph(this.store, numbering)
    const { bodies, positionOf } = this.bodies(numbering.end)
    type Encoding = {
      name: GraphOverlayName<Values>
      spec: GraphOverlaySpec<unknown>
      scopes: Map<string, Layout>
      matched: number
    }
    const encodings: Encoding[] = []
    const bySubject = new Map<string, Encoding[]>()
    for (const name of this.writtenNames) {
      const spec = graphScopedSpec(this.registry, name)
      const encoding = {
        name,
        spec,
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
    for (const [subject, ofSubject] of bySubject) {
      const scopeKeys = new PrefixKeys()
      const nodes: number[] = []
      await forEachGraphSubject(this.store.spec, graph, subject, path => {
        const scopeKey = scopeKeys.of(path, path.length - 1)[path.length - 1]
        nodes.length = path.length
        for (let at = 0; at < path.length; at++) {
          nodes[at] = numbering.node(path[at] ?? -1)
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
          const entries = this.entriesAt(encoding.name, nodes)
          if (!entries) {
            laidOut.texts.push(undefined)
            continue
          }
          encoding.matched++
          const { text, value } = this.written(encoding, entries, positionOf)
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
    { name, spec }: { name: string; spec: GraphOverlaySpec<unknown> },
    entries: Entries,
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
      const entry = firstEntry(entries)
      if (!entry) {
        throw new Error(`Overlay ${name} holds a subject with no value`)
      }
      return one(...entry)
    }
    const sorted = [...entries]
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
    for (const name of this.writtenNames) {
      const { references } = graphScopedSpec(this.registry, name)
      if (references === undefined) {
        continue
      }
      const texts = byName.get(references) ?? new Map<string, unknown>()
      byName.set(references, texts)
      for (const [, entries] of this.subjectEntries(name)) {
        for (const [text, value] of entries) {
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
      yield graphOverlayBodyText(this.store.spec, name, text)
    }
    for (let layout = scoped.shift(); layout; layout = scoped.shift()) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const { name, scope, texts, valueOf } = layout
      const form = await layOutGraphOverlayTexts(texts, valueOf.keys())
      if (form) {
        yield graphOverlayRecordText(
          this.store.spec,
          name,
          scope,
          texts.length,
          form,
        )
      }
    }
  }

  chunks(size = 1 << 16): AsyncGenerator<string> {
    return documentChunks(this.records(), size)
  }

  async document(): Promise<unknown[]> {
    const doc: unknown[] = []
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
    name: GraphOverlayName<Values>,
    path: readonly number[],
    value: unknown,
  ): void {
    this.add(name, path, value)
  }

  private hold(
    held: HeldValues,
    path: readonly number[],
    entries: EntryList,
  ): void {
    const [first] = entries
    if (!first) {
      throw new Error('A subject with no value')
    }
    const id = held.paths.intern(path)
    held.texts.push(first[0])
    held.values.push(first[1])
    if (entries.length > 1) {
      held.more.set(id, new Map(entries))
    }
  }

  private add(
    name: GraphOverlayName<Values>,
    path: readonly number[],
    value: unknown,
    text?: string,
    checked = false,
  ): void {
    const spec = graphScopedSpec(this.registry, name)
    const kinds = subjectKinds(this.store.spec, spec.subject)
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
        : graphReferencedSpec(this.registry, name, spec.references)
    if (!checked && (!spec.isValue(value) || (body && !body.isValue(value)))) {
      throw new GraphOverlayError(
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
    const overlay = this.loaded?.overlays.get(name)
    if (overlay && held.paths.find(path) < 0) {
      const loaded = this.loadedAt(name, path)
      if (loaded) {
        this.hold(held, path, loaded)
        overlay.pulled++
      }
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
      throw new GraphOverlayError(
        'O3',
        name,
        `has two values for one ${spec.subject}`,
      )
    }
    if (!spec.isValue(merged) || (body && !body.isValue(merged))) {
      throw new GraphOverlayError(
        'O3',
        name,
        `merges to ${canonicalJson(merged)}, which its spec refuses`,
      )
    }
    held.texts[id] = this.heldText(spec.references, canonicalJson(merged))
    held.values[id] = merged
  }
}

/** The overlays of a Rich SBOM store. */
export class RichSBOMOverlays<P, Values> extends GraphOverlays<
  RichSBOMStore<P>,
  Values
> {
  static async load<P, Values>(
    doc: readonly unknown[],
    idOf: (id: P) => string,
    registry: GraphOverlayRegistry<Values>,
    options: GraphOverlayLoadOptions = {},
  ): Promise<RichSBOMOverlays<P, Values>> {
    const { store } = await RichSBOMStore.load(doc, idOf)
    const overlays = new RichSBOMOverlays(store, registry)
    await overlays.readDocument(doc, options)
    return overlays
  }

  override async encode(): Promise<
    (RichSBOMOverlayBody | RichSBOMOverlayRecord)[]
  > {
    const { bodies, scoped } = await this.encoded()
    return [
      ...bodies.map(
        ({ name, value }): RichSBOMOverlayBody => ({
          type: 'overlay',
          name,
          value,
        }),
      ),
      ...scoped.map(
        ({ name, scope, subjects, form }): RichSBOMOverlayRecord => ({
          type: 'overlay',
          name,
          scope,
          subjects,
          ...form,
        }),
      ),
    ]
  }

  override async document(): Promise<RichSBOM> {
    const doc: RichSBOM = []
    for await (const text of this.records()) {
      doc.push(JSON.parse(text))
    }
    return doc
  }
}

export async function composeRichSBOMOverlays<P, Values>(
  registry: GraphOverlayRegistry<Values>,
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

export type RichSBOMRebinding = GraphRebound

/** `to`'s store must be `from`'s graph with `cut` cut out (§6). */
export async function rebindRichSBOMOverlays<P, Q, Values>(
  from: RichSBOMOverlays<P, Values>,
  to: RichSBOMOverlays<Q, Values>,
  cut: RichSBOMCut,
): Promise<RichSBOMRebinding> {
  const numbering = await from.store.documentNumbering()
  const kindAt = (at: number) => {
    const node = numbering.nodeAt(at)
    return node === undefined ? undefined : from.store.kindOf(node)
  }
  for (const [workspace, dependencies] of cut) {
    if (kindAt(workspace) !== 'workspace') {
      throw new Error(`Position ${workspace} is not a workspace`)
    }
    for (const at of dependencies) {
      if (kindAt(at) !== 'dependency') {
        throw new Error(`Position ${at} is not a dependency`)
      }
    }
  }
  return rebindGraphOverlays(from, to, cut)
}

export type RichSBOMBodies = GraphOverlayBodies
export type RichSBOMLoadOptions = GraphOverlayLoadOptions

export type RichSBOMRegisteredOverlay<Name extends string = string> =
  GraphRegisteredOverlay<Name>

export const registeredRichSBOMOverlays: <Values>(
  registry: RichSBOMRegistry<Values>,
  scoped: ReadonlyMap<string, readonly Record<string, unknown>[]>,
) => (GraphRegisteredOverlay<GraphOverlayName<Values>> | GraphOverlayError)[] =
  registeredGraphOverlays

export const richSBOMOverlayValueCheck: (
  overlay: Omit<RichSBOMRegisteredOverlay, 'records'>,
  bodies: RichSBOMBodies,
) => (raw: unknown) => unknown[] | GraphOverlayError = graphOverlayValueCheck
