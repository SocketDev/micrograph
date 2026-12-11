import { hash } from 'node:crypto'

import { canonicalJson, canonicalJsonOfTexts, compareCodeUnits, isJsonObject } from './canonical-json.js'
import { firstDifference } from './json-difference.js'

import type { JsonValue } from './canonical-json.js'

/** A JSON value read with no order in its unordered lists, and no member holding an empty one. */
export type UnorderedJson = {
  readonly value: JsonValue
  // Equal for values equal as unordered JSON, when ranked together.
  readonly rank: string
}

type Scalar = string | number | boolean | null

/**
 * Which lists of a value have no order, by a state for each place in it; an
 * empty unordered list is read as absent. States are scalars, so places read
 * alike share their ranking.
 */
export type ListOrder<S extends Scalar> = {
  readonly root: S
  readonly member: (state: S, name: string) => S
  readonly item: (state: S) => S
  readonly unordered: (state: S) => boolean
}

export const EVERY_LIST_UNORDERED: ListOrder<null> = {
  root: null,
  member: () => null,
  item: () => null,
  unordered: () => true,
}

type Part = string | number
type Node = { readonly height: number; signature: readonly Part[]; rank: number }
type Place<S extends Scalar> = { readonly value: JsonValue; readonly state: S; node?: Node }
// An object's kept members by name, or a list's items, ordered once they are ranked.
type Composite<S extends Scalar> = Place<S> & {
  readonly entries?: readonly (readonly [string, Place<S>])[]
  children: readonly Place<S>[]
}

// One value can sit in places read differently, so composites are keyed by state too.
class ByState<S extends Scalar, T> {
  private readonly held = new Map<S, Map<JsonValue, T>>()
  private last: { state: S; byValue: Map<JsonValue, T> } | undefined

  get(place: Place<S>): T | undefined {
    return this.byValue(place.state).get(place.value)
  }

  set(place: Place<S>, found: T): void {
    this.byValue(place.state).set(place.value, found)
  }

  private byValue(state: S): Map<JsonValue, T> {
    if (this.last?.state === state) {
      return this.last.byValue
    }
    let byValue = this.held.get(state)
    if (!byValue) {
      byValue = new Map()
      this.held.set(state, byValue)
    }
    this.last = { state, byValue }
    return byValue
  }
}

function compareSignatures(a: readonly Part[], b: readonly Part[]): number {
  for (let at = 0; at < Math.min(a.length, b.length); at++) {
    const x = a[at]
    const y = b[at]
    if (x === y || x === undefined || y === undefined) {
      continue
    }
    if (typeof x === 'number' && typeof y === 'number') {
      return x - y
    }
    return compareCodeUnits(String(x), String(y))
  }
  return a.length - b.length
}

/** The unordered digest of `value` (spec §6), equal for values equal as unordered JSON. */
export function unorderedDigest<S extends Scalar>(value: JsonValue, order: ListOrder<S>): string {
  // A held container is written as its digest, so a text grows with its own members, not with what they hold.
  const digest = (value: JsonValue, state: S): string => {
    if (Array.isArray(value)) {
      const item = order.item(state)
      const texts = value.map(element => written(element, item))
      return sha256(`[${(order.unordered(state) ? texts.sort(compareCodeUnits) : texts).join(',')}]`)
    }
    if (!isJsonObject(value)) {
      return sha256(canonicalJson(value))
    }
    const members = Object.entries(value).map(([name, member]): [string, string | undefined] => {
      const place = order.member(state, name)
      return [name, Array.isArray(member) && member.length === 0 && order.unordered(place) ? undefined : written(member, place)]
    })
    return sha256(canonicalJsonOfTexts(Object.fromEntries(members)))
  }
  const written = (value: JsonValue, state: S): string =>
    typeof value === 'object' && value !== null ? `"${digest(value, state)}"` : canonicalJson(value)
  return digest(value, order.root)
}

const sha256 = (text: string): string => hash('sha256', text, 'hex')

/** Where two values first differ as unordered JSON, indexing unordered lists in canonical order. */
export function unorderedDifference<S extends Scalar>(
  a: JsonValue,
  b: JsonValue,
  order: ListOrder<S>,
): string | undefined {
  const [x, y] = rankUnordered([a, b], order)
  if (!x || !y || x.rank === y.rank) {
    return undefined
  }
  return firstDifference(x.value, y.value) ?? ''
}

// Ranks level by level from the leaves, as in Aho, Hopcroft and Ullman's tree
// isomorphism test, so the cost tracks the values' size rather than size times depth.
export function rankUnordered<S extends Scalar>(values: readonly JsonValue[], order: ListOrder<S>): UnorderedJson[] {
  const scalars = new Map<Scalar, Node>()
  const nodes = new ByState<S, Node>()
  const nodeOf = (place: Place<S>): Node => {
    if (place.node) {
      return place.node
    }
    const { value } = place
    if (typeof value !== 'object' || value === null) {
      let found = scalars.get(value)
      if (!found) {
        found = { height: 0, signature: ['s', canonicalJson(value)], rank: 0 }
        scalars.set(value, found)
      }
      place.node = found
      return found
    }
    const found = nodes.get(place)
    if (!found) {
      throw new Error('A list or object is ranked before what it holds')
    }
    place.node = found
    return found
  }
  const roots: Place<S>[] = values.map(value => ({ value, state: order.root }))
  // Post-order, so a composite comes after everything it holds, shared or not.
  const composites: Composite<S>[] = []
  const seen = new ByState<S, true>()
  const stack: { place: Place<S>; composite?: Composite<S> }[] = roots.map(place => ({ place }))
  for (let next = stack.pop(); next !== undefined; next = stack.pop()) {
    const { place, composite } = next
    if (typeof place.value !== 'object' || place.value === null) {
      nodeOf(place)
    } else if (composite) {
      composites.push(composite)
    } else if (!seen.get(place)) {
      seen.set(place, true)
      const composite = compositeOf(place, order)
      stack.push({ place, composite })
      for (const child of composite.children) {
        stack.push({ place: child })
      }
    }
  }
  const levels: { node: Node; composite?: Composite<S> }[][] = [[...scalars.values()].map(node => ({ node }))]
  for (const composite of composites) {
    const height = composite.children.reduce<number>((most, child) => Math.max(most, nodeOf(child).height + 1), 0)
    const node: Node = { height, signature: [], rank: 0 }
    nodes.set(composite, node)
    ;(levels[height] ??= []).push({ node, composite })
  }
  // A level's signatures name only lower levels' ranks, so each level is
  // signed and ranked once every level below it is.
  for (const level of levels) {
    for (const { node, composite } of level) {
      if (composite?.entries) {
        node.signature = [
          'o',
          ...composite.entries.flatMap(([name, member]) => {
            const child = nodeOf(member)
            return [name, child.height, child.rank]
          }),
        ]
      } else if (composite) {
        const unordered = order.unordered(composite.state)
        if (unordered) {
          composite.children = [...composite.children].sort((x, y) => compareNodes(nodeOf(x), nodeOf(y)))
        }
        node.signature = [
          unordered ? 'a' : 'l',
          ...composite.children.flatMap(child => [nodeOf(child).height, nodeOf(child).rank]),
        ]
      }
    }
    level.sort((x, y) => compareSignatures(x.node.signature, y.node.signature))
    let rank = -1
    let last: readonly Part[] | undefined
    for (const { node } of level) {
      if (!last || compareSignatures(last, node.signature) !== 0) {
        rank++
        last = node.signature
      }
      node.rank = rank
    }
    for (const { node } of level) {
      node.signature = []
    }
  }

  const built = new ByState<S, JsonValue>()
  const canonical = (place: Place<S>): JsonValue =>
    typeof place.value === 'object' && place.value !== null ? (built.get(place) ?? place.value) : place.value
  for (const composite of composites) {
    const { entries, children } = composite
    built.set(
      composite,
      entries ? Object.fromEntries(entries.map(([name, member]) => [name, canonical(member)])) : children.map(canonical),
    )
  }
  return roots.map(place => {
    const node = nodeOf(place)
    return { value: canonical(place), rank: `${node.height}.${node.rank}` }
  })
}

function compareNodes(x: Node, y: Node): number {
  return x.height - y.height || x.rank - y.rank
}

function compositeOf<S extends Scalar>({ value, state }: Place<S>, order: ListOrder<S>): Composite<S> {
  if (Array.isArray(value)) {
    const item = order.item(state)
    return { value, state, children: value.map(element => ({ value: element, state: item })) }
  }
  const entries = isJsonObject(value)
    ? Object.entries(value)
        .map(([name, member]): [string, Place<S>] => [name, { value: member, state: order.member(state, name) }])
        .filter(([, member]) => !(Array.isArray(member.value) && member.value.length === 0 && order.unordered(member.state)))
        .sort(([x], [y]) => compareCodeUnits(x, y))
    : []
  return { value, state, entries, children: entries.map(([, member]) => member) }
}
