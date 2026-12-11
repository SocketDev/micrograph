import { compareCodeUnits } from '../util/canonical-json.js'
import { isObject, isPosition } from '../format/document.js'
import { graphAlternativeOf, graphValueCheck } from '../graph/graph-spec.js'
import { GraphOverlayError, readGraphOverlay } from './overlay-forms.js'
import { GRAPH_NOTHING, GRAPH_SCALAR, graphBeside, graphChunkSpot, graphHolding, graphJsonCounted } from './overlay-records.js'

import type { GraphValueType } from '../graph/graph-spec.js'
import type { GraphOverlayReading } from './overlay-forms.js'
import type { GraphCounted } from './overlay-records.js'

type ObjectType = Extract<GraphValueType, { type: 'object' }>
type MapType = Extract<GraphValueType, { type: 'map' }>
type ListType = Extract<GraphValueType, { type: 'list' }>

const NATURAL: GraphValueType = { type: 'natural' }
const NUMBERS: GraphValueType = { type: 'list', items: NATURAL }
const STRING: GraphValueType = { type: 'string' }

/** The type of a spot's own records' values (§8 Items): an item number, a list of them, or the value. */
export function graphWrittenType(type: GraphValueType): GraphValueType {
  switch (type.type) {
    case 'ref':
      return graphWrittenType(type.value)
    case 'object':
    case 'shared':
      return NATURAL
    case 'list':
    case 'map':
      return NUMBERS
    case 'hex':
      return STRING
    default:
      return type
  }
}

/** Whether a value of `type` is written other than as read. */
export function graphWrittenApart(type: GraphValueType): boolean {
  switch (type.type) {
    case 'ref':
      return graphWrittenApart(type.value)
    case 'object':
    case 'shared':
    case 'list':
    case 'map':
    case 'hex':
    case 'union':
      return true
    default:
      return false
  }
}

function resolved(type: GraphValueType): GraphValueType {
  return type.type === 'ref' ? resolved(type.value) : type
}

const spotsBelow = new Map<string, Map<string, string>>()

/** A spot below `spot`: a member's, an alternative's, or a list's elements' with an empty step. */
export function graphSpotBelow(spot: string, step: string): string {
  let below = spotsBelow.get(spot)
  if (!below) {
    below = new Map()
    spotsBelow.set(spot, below)
  }
  let found = below.get(step)
  if (found === undefined) {
    found = graphChunkSpot(spot, [step])
    below.set(step, found)
  }
  return found
}

type Space = { readonly id: string; readonly type: GraphValueType; readonly shared: boolean }

function heldSpace(spot: string, type: GraphValueType): Space {
  const held = resolved(type)
  return held.type === 'shared'
    ? graphSharedSpace(held.name, held.value)
    : { id: spot, type: held, shared: false }
}

const entryTypes = new WeakMap<MapType, ObjectType>()

// A map is the list of its entries, in key order.
function entryType(type: MapType): ObjectType {
  let entry = entryTypes.get(type)
  if (!entry) {
    entry = {
      type: 'object',
      properties: new Map([
        ['key', STRING],
        ['value', type.values],
      ]),
      required: ['key', 'value'],
    }
    entryTypes.set(type, entry)
  }
  return entry
}

function elementSpace(spot: string, list: ListType | MapType): Space {
  return list.type === 'list'
    ? heldSpace(graphSpotBelow(spot, ''), list.items)
    : { id: graphSpotBelow(spot, ''), type: entryType(list), shared: false }
}

function entriesOf(map: object): { key: string; value: unknown }[] {
  return Object.entries(map)
    .sort(([x], [y]) => compareCodeUnits(x, y))
    .map(([key, value]) => ({ key, value }))
}

const sortedMembers = new WeakMap<ObjectType, [string, GraphValueType][]>()

function members(type: ObjectType): [string, GraphValueType][] {
  let found = sortedMembers.get(type)
  if (!found) {
    found = [...type.properties].sort(([x], [y]) => compareCodeUnits(x, y))
    sortedMembers.set(type, found)
  }
  return found
}

function memberOf(value: unknown, member: string): unknown {
  return isObject(value) && Object.hasOwn(value, member) ? value[member] : undefined
}

/** A writer's item spaces (§8 Items): each distinct value held there once, sorted by canonical JSON. */
export class GraphItemWriter {
  private readonly spaces = new Map<
    string,
    { readonly space: Space; readonly items: Map<string, unknown>; numbers?: Map<string, number> }
  >()
  // Each union spot's values, by the alternative that holds them.
  private readonly chosen = new Map<string, Map<unknown, number>>()

  constructor(private readonly textOf: (value: unknown) => string) {}

  collect(spot: string, type: GraphValueType, value: unknown): void {
    const at = resolved(type)
    switch (at.type) {
      case 'union': {
        const index = graphAlternativeOf(at, value)
        const [name, alternative] = [...at.alternatives][index] ?? []
        if (name === undefined || alternative === undefined) {
          throw new Error(`${spot} holds a value no alternative accepts`)
        }
        let chosen = this.chosen.get(spot)
        if (!chosen) {
          chosen = new Map()
          this.chosen.set(spot, chosen)
        }
        chosen.set(value, index)
        this.collect(graphSpotBelow(spot, name), alternative, value)
        return
      }
      case 'object':
      case 'shared':
        this.item(heldSpace(spot, at), value)
        return
      case 'list':
      case 'map': {
        const space = elementSpace(spot, at)
        for (const element of this.elements(at, value)) {
          this.item(space, element)
        }
        return
      }
      default:
        return
    }
  }

  private elements(type: GraphValueType, value: unknown): unknown[] {
    if (type.type === 'map' && typeof value === 'object' && value !== null) {
      return entriesOf(value)
    }
    if (!Array.isArray(value)) {
      throw new Error('A list type holds no list')
    }
    const elements: unknown[] = value
    return elements
  }

  private item(space: Space, value: unknown): void {
    let held = this.spaces.get(space.id)
    if (!held) {
      held = { space, items: new Map() }
      this.spaces.set(space.id, held)
    }
    const text = this.textOf(value)
    if (held.items.has(text)) {
      return
    }
    held.items.set(text, value)
    const type = resolved(space.type)
    if (type.type === 'object') {
      for (const [member, below] of members(type)) {
        const each = memberOf(value, member)
        if (each !== undefined) {
          this.collect(graphSpotBelow(space.id, member), below, each)
        }
      }
    } else {
      this.collect(space.id, type, value)
    }
  }

  number(): void {
    for (const held of this.spaces.values()) {
      // The default order compares code units.
      const sorted = [...held.items.keys()].sort()
      held.numbers = new Map(sorted.map((text, at) => [text, at]))
    }
  }

  private numberOf(id: string, value: unknown): number {
    const number = this.spaces.get(id)?.numbers?.get(this.textOf(value))
    if (number === undefined) {
      throw new Error(`${id} holds no item ${this.textOf(value)}`)
    }
    return number
  }

  /** A value at `spot` as its record writes it. */
  written(spot: string, type: GraphValueType, value: unknown): unknown {
    const at = resolved(type)
    switch (at.type) {
      case 'object':
      case 'shared':
        return this.numberOf(heldSpace(spot, at).id, value)
      case 'list':
      case 'map': {
        const space = elementSpace(spot, at)
        return this.elements(at, value).map(element => this.numberOf(space.id, element))
      }
      case 'hex':
        return typeof value === 'string' ? Buffer.from(value, 'hex').toString('base64') : value
      default:
        return value
    }
  }

  /** Each space's records: their spots, and the values of the space's items there, in item order. */
  *columns(): Generator<{ spot: string; type: GraphValueType; values: unknown[] }> {
    for (const { space, items, numbers } of this.spaces.values()) {
      const values = [...(numbers?.keys() ?? [])].map(text => items.get(text))
      const type = resolved(space.type)
      const below: [string, GraphValueType, unknown[]][] =
        type.type === 'object'
          ? members(type).map(([member, memberType]) => [
              graphSpotBelow(space.id, member),
              memberType,
              values.map(value => memberOf(value, member)),
            ])
          : [[space.id, type, values]]
      for (const [spot, memberType, column] of below) {
        yield* this.alternatives(spot, memberType, column)
      }
    }
  }

  private *alternatives(
    spot: string,
    type: GraphValueType,
    values: unknown[],
  ): Generator<{ spot: string; type: GraphValueType; values: unknown[] }> {
    const at = resolved(type)
    if (at.type !== 'union') {
      yield { spot, type, values }
      return
    }
    const held = this.chosen.get(spot)
    const chosen = values.map(value => (value === undefined ? -1 : (held?.get(value) ?? graphAlternativeOf(at, value))))
    for (const [index, [name, alternative]] of [...at.alternatives].entries()) {
      yield* this.alternatives(
        graphSpotBelow(spot, name),
        alternative,
        values.map((value, item) => (chosen[item] === index ? value : undefined)),
      )
    }
  }
}

// A value as read, and its items as read (§8).
type Read = GraphCounted & { readonly value: unknown }

type ItemColumn = {
  // Absent where the item is the column's value, not an object of members.
  readonly member: string | undefined
  readonly at: (number: number) => Read | undefined
}

type ReadSpot = {
  readonly type: GraphValueType
  readonly space: Space
  readonly subjects: number
  readonly reading: GraphOverlayReading
  // `values` are sorted as read; `entries` are not.
  readonly sorted: boolean
  read?: readonly Read[]
}

type ReadSpace = {
  readonly space: Space
  count: number | undefined
  readonly items: (Read | undefined)[]
  readonly held: boolean[]
  // Items whose read was refused, already reported.
  readonly refused: boolean[]
  most: number
  columns?: readonly ItemColumn[]
  readonly check: (value: unknown) => boolean
}

function scalar(value: unknown): Read {
  return { value, ...GRAPH_SCALAR }
}

function own(target: Record<string, unknown>, key: string, value: unknown): void {
  if (key === '__proto__') {
    Object.defineProperty(target, key, { value, enumerable: true, writable: true, configurable: true })
  } else {
    target[key] = value
  }
}

function refused(name: string, detail: string): never {
  throw new GraphOverlayError('O3', name, detail)
}

function base64Hex(spot: string, written: unknown): string {
  if (typeof written !== 'string') {
    return refused(spot, 'holds no base64 where its type has hex')
  }
  const bytes = Buffer.from(written, 'base64')
  if (bytes.length === 0 || bytes.toString('base64') !== written) {
    return refused(spot, `holds ${JSON.stringify(written)}, no base64 of one byte or more`)
  }
  return bytes.toString('hex')
}

/**
 * Reads values as written into values as read through the document's item
 * spaces (§8 Items), checking each space's records and items (O1 to O3).
 */
export class GraphItemReader {
  private readonly spaces = new Map<string, ReadSpace>()
  private readonly spots = new Map<string, ReadSpot>()

  constructor(
    private readonly charge: (owner: string, counted: GraphCounted) => void,
    private readonly textOf: (value: unknown) => string,
    // Whether the spec of the shared type `name` accepts `value`.
    private readonly sharedAccepts: (name: string, value: unknown) => boolean,
  ) {}

  /**
   * Reads the records of item spaces in their forms: each record whose owner
   * `spotsOf` knows, but an overlay's own, which must name one of its spots.
   */
  async prepare(
    scoped: ReadonlyMap<string, readonly Record<string, unknown>[]>,
    spotsOf: (owner: string) => ReadonlyMap<string, GraphItemSpot> | undefined,
    isOverlay: (name: string) => boolean,
    // A record with its lists read out of their chunks, values as written.
    readRecord: (name: string, type: GraphValueType, record: Record<string, unknown>) => Record<string, unknown>,
  ): Promise<void> {
    for (const [spot, records] of scoped) {
      const owner = spot.split('/')[0] ?? spot
      const spots = spotsOf(owner)
      if (!spots || isOverlay(spot)) {
        continue
      }
      const known = spots.get(spot)
      if (!known) {
        throw new GraphOverlayError('O1', spot, `names no spot of ${owner}`)
      }
      const [record, ...more] = records
      if (!record) {
        continue
      }
      const { scope, subjects } = record
      if (more.length > 0 || !Array.isArray(scope) || scope.length > 0) {
        throw new GraphOverlayError('O1', spot, 'has a record of an item space with a scope but []')
      }
      if (!isPosition(subjects)) {
        throw new GraphOverlayError('O2', spot, 'has no subject count')
      }
      const written = readRecord(spot, graphWrittenType(known.type), record)
      const reading = await readGraphOverlay(spot, written, subjects, undefined)
      this.spots.set(spot, { ...known, subjects, reading, sorted: 'values' in written })
    }
  }

  /** A value at `spot`, of a type other than a union, as read from its value as written. */
  read(spot: string, type: GraphValueType, written: unknown): Read {
    const at = resolved(type)
    switch (at.type) {
      case 'object':
      case 'shared':
        return this.item(this.space(heldSpace(spot, at)), written, spot)
      case 'list':
      case 'map': {
        const space = elementSpace(spot, at)
        if (!Array.isArray(written)) {
          return refused(spot, 'holds no list of item numbers')
        }
        const numbers: unknown[] = written
        const elements = this.space(space)
        const read = numbers.map(number => this.item(elements, number, spot))
        if (at.type === 'map') {
          return this.map(spot, read)
        }
        return { value: read.map(({ value }) => value), ...graphHolding(read.reduce(graphBeside, GRAPH_NOTHING)) }
      }
      case 'hex':
        return scalar(base64Hex(spot, written))
      case 'json':
        return { value: written, ...graphJsonCounted(written) }
      case 'union':
        return refused(spot, 'holds a union in one record')
      default:
        return scalar(written)
    }
  }

  private map(spot: string, entries: readonly Read[]): Read {
    const map: Record<string, unknown> = {}
    let items = 1
    let depth = 0
    let last: string | undefined
    for (const { value, items: entryItems, depth: entryDepth } of entries) {
      const key = memberOf(value, 'key')
      if (typeof key !== 'string' || (last !== undefined && compareCodeUnits(last, key) >= 0)) {
        return refused(spot, 'holds map entries out of key order or repeated')
      }
      last = key
      own(map, key, memberOf(value, 'value'))
      // An entry holds its key and value; the map holds the value.
      items += entryItems - 2
      depth = Math.max(depth, entryDepth - 1)
    }
    return { value: map, items, depth: depth + 1 }
  }

  private space(space: Space): ReadSpace {
    let read = this.spaces.get(space.id)
    if (!read) {
      read = {
        space,
        count: undefined,
        items: [],
        held: [],
        refused: [],
        most: -1,
        check: space.shared ? this.sharedCheck(space) : () => true,
      }
      this.spaces.set(space.id, read)
    }
    return read
  }

  private sharedCheck({ id, type }: Space): (value: unknown) => boolean {
    const check = graphValueCheck(type)
    return value => check(value) && this.sharedAccepts(id, value)
  }

  private item(space: ReadSpace, number: unknown, by: string): Read {
    const { id } = space.space
    if (!isPosition(number)) {
      return refused(by, `holds ${JSON.stringify(number)}, no item number of ${id}`)
    }
    space.held[number] = true
    space.most = Math.max(space.most, number)
    const known = space.items[number]
    if (known) {
      return known
    }
    const columns = this.columnsOf(space)
    if (space.count !== undefined && number >= space.count) {
      return refused(by, `holds item ${number} of ${id}, which has ${space.count}`)
    }
    try {
      const read = this.assemble(space, columns, number)
      space.items[number] = read
      return read
    } catch (error) {
      space.refused[number] = true
      throw error
    }
  }

  private assemble(space: ReadSpace, columns: readonly ItemColumn[], number: number): Read {
    const { id } = space.space
    let read: Read
    if (columns.length === 1 && columns[0]?.member === undefined) {
      read = columns[0]?.at(number) ?? refused(id, `has no value for item ${number}`)
    } else {
      const value: Record<string, unknown> = {}
      let counted = GRAPH_NOTHING
      for (const { member, at } of columns) {
        const each = at(number)
        if (each && member !== undefined) {
          own(value, member, each.value)
          counted = graphBeside(counted, each)
        }
      }
      read = { value, ...graphHolding(counted) }
    }
    this.charge(id, read)
    if (!space.check(read.value)) {
      return refused(id, `has an item ${number} its type refuses`)
    }
    return read
  }

  private columnsOf(space: ReadSpace): readonly ItemColumn[] {
    if (space.columns) {
      return space.columns
    }
    const { id } = space.space
    const type = resolved(space.space.type)
    const columns =
      type.type === 'object'
        ? members(type).map(([member, below]) => ({
            member,
            at: this.column(space, graphSpotBelow(id, member), below),
          }))
        : [{ member: undefined, at: this.column(space, id, type) }]
    space.columns = columns
    return columns
  }

  // The values a space's items have at `spot`, of a member's or the item's type.
  private column(space: ReadSpace, spot: string, type: GraphValueType): (number: number) => Read | undefined {
    const at = resolved(type)
    if (at.type === 'union') {
      const alternatives = [...at.alternatives].map(([name, alternative]) =>
        this.column(space, graphSpotBelow(spot, name), alternative),
      )
      return number => {
        let found: Read | undefined
        for (const [index, alternative] of alternatives.entries()) {
          const each = alternative(number)
          if (!each) {
            continue
          }
          if (found) {
            return refused(spot, `has two alternatives for item ${number}`)
          }
          if (graphAlternativeOf(at, each.value) !== index) {
            return refused(spot, `holds item ${number} in an alternative not the first that accepts it`)
          }
          found = each
        }
        return found
      }
    }
    const read = this.spot(space, spot)
    const listed = read?.read
    if (!read || !listed) {
      return () => undefined
    }
    const { reading } = read
    return number => {
      const k = reading.indexAt(number)
      return k < 0 ? undefined : listed[k]
    }
  }

  private spot(space: ReadSpace, spot: string): ReadSpot | undefined {
    const found = this.spots.get(spot)
    if (!found || found.read) {
      return found
    }
    const { subjects, type, reading, sorted } = found
    if (space.count === undefined) {
      space.count = subjects
    } else if (space.count !== subjects) {
      throw new GraphOverlayError('O2', spot, `has ${subjects} subjects where ${space.space.id} has ${space.count} items`)
    }
    let last: string | undefined
    found.read = reading.listed.map(written => {
      const each = this.read(spot, type, written)
      if (sorted) {
        const text = this.textOf(each.value)
        if (last !== undefined && compareCodeUnits(last, text) >= 0) {
          refused(spot, 'has values out of order or repeated')
        }
        last = text
      }
      return each
    })
    return found
  }

  /**
   * Once the values are read: each space's items are distinct and in order,
   * and, if every value was read, each item of an overlay's space is held by one.
   */
  finish(everyValueRead = true): void {
    for (const [spot, { space, read }] of this.spots) {
      if (!read) {
        this.spot(this.space(space), spot)
      }
    }
    for (const space of this.spaces.values()) {
      const { id } = space.space
      const count = space.count ?? space.most + 1
      space.count = count
      let last: string | undefined
      for (let number = 0; number < count; number++) {
        if (everyValueRead && !space.space.shared && space.held[number] !== true) {
          refused(id, `has item ${number}, which no value holds`)
        }
        if (space.refused[number]) {
          continue
        }
        const text = this.textOf(this.item(space, number, id).value)
        if (last !== undefined && compareCodeUnits(last, text) >= 0) {
          refused(id, 'has items out of order or repeated')
        }
        last = text
      }
    }
  }
}

/** A spot of an item space's records: its type, and the space whose items it covers. */
export type GraphItemSpot = { readonly type: GraphValueType; readonly space: GraphItemSpace }

export type GraphItemSpace = Space

/** Every spot below a value of `type` at `spot` (§8 Items), but those of its shared types. */
export function graphSpotsBelow(
  spot: string,
  type: GraphValueType,
  over?: GraphItemSpace,
  found = new Map<string, GraphItemSpot>(),
): Map<string, GraphItemSpot> {
  const at = resolved(type)
  switch (at.type) {
    case 'union':
      for (const [name, alternative] of at.alternatives) {
        const each = graphSpotBelow(spot, name)
        if (over) {
          found.set(each, { type: alternative, space: over })
        }
        graphSpotsBelow(each, alternative, over, found)
      }
      break
    case 'object': {
      const space = over?.id === spot ? over : { id: spot, type: at, shared: false }
      for (const [member, below] of members(at)) {
        const each = graphSpotBelow(spot, member)
        if (resolved(below).type !== 'union') {
          found.set(each, { type: below, space })
        }
        graphSpotsBelow(each, below, space, found)
      }
      break
    }
    case 'list':
    case 'map': {
      const space = elementSpace(spot, at)
      if (!space.shared) {
        graphSpaceSpots(space, found)
      }
      break
    }
    default:
      break
  }
  return found
}

/** The spots of the records over a space's items. */
export function graphSpaceSpots(
  space: GraphItemSpace,
  found = new Map<string, GraphItemSpot>(),
): Map<string, GraphItemSpot> {
  const at = resolved(space.type)
  if (at.type !== 'object' && at.type !== 'union') {
    found.set(space.id, { type: space.type, space })
  }
  return graphSpotsBelow(space.id, at, space, found)
}

export function graphSharedSpace(name: string, type: GraphValueType): GraphItemSpace {
  return { id: name, type, shared: true }
}
