import { canonicalJson, compareCodeUnits, isJsonObject } from './canonical-json.js'

import type { JsonValue } from './canonical-json.js'

/** A JSON value read with no order in its lists, and no member holding an empty list. */
export type UnorderedJson = {
  readonly value: JsonValue
  // Equal for values equal as unordered JSON, when ranked together.
  readonly rank: string
}

type Part = string | number
type Node = { readonly height: number; signature: readonly Part[]; rank: number }
type Scalar = string | number | boolean | null
// An object's kept members by name, or a list's items, ordered once they are ranked.
type Composite = {
  readonly value: JsonValue
  readonly entries?: readonly (readonly [string, JsonValue])[]
  children: readonly JsonValue[]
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

// Ranks level by level from the leaves, as in Aho, Hopcroft and Ullman's tree
// isomorphism test, so the cost tracks the values' size rather than size times depth.
export function rankUnordered(values: readonly JsonValue[]): UnorderedJson[] {
  const scalars = new Map<Scalar, Node>()
  const nodes = new Map<JsonValue, Node>()
  const nodeOf = (value: JsonValue): Node => {
    if (typeof value !== 'object' || value === null) {
      let found = scalars.get(value)
      if (!found) {
        found = { height: 0, signature: ['s', canonicalJson(value)], rank: 0 }
        scalars.set(value, found)
      }
      return found
    }
    const found = nodes.get(value)
    if (!found) {
      throw new Error('A list or object is ranked before what it holds')
    }
    return found
  }
  // Post-order, so a composite comes after everything it holds, shared or not.
  const composites: Composite[] = []
  const seen = new Set<JsonValue>()
  const stack: { value: JsonValue; composite?: Composite }[] = values.map(value => ({ value }))
  for (let next = stack.pop(); next !== undefined; next = stack.pop()) {
    const { value, composite } = next
    if (typeof value !== 'object' || value === null) {
      nodeOf(value)
    } else if (composite) {
      composites.push(composite)
    } else if (!seen.has(value)) {
      seen.add(value)
      const composite: Composite = Array.isArray(value)
        ? { value, children: value }
        : { value, entries: entriesOf(value), children: [] }
      if (composite.entries) {
        composite.children = composite.entries.map(([, member]) => member)
      }
      stack.push({ value, composite })
      for (const child of composite.children) {
        stack.push({ value: child })
      }
    }
  }
  const levels: { node: Node; composite?: Composite }[][] = [[...scalars.values()].map(node => ({ node }))]
  for (const composite of composites) {
    const height = composite.children.reduce<number>((most, child) => Math.max(most, nodeOf(child).height + 1), 0)
    const node: Node = { height, signature: [], rank: 0 }
    nodes.set(composite.value, node)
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
        composite.children = [...composite.children].sort((x, y) => compareNodes(nodeOf(x), nodeOf(y)))
        node.signature = ['a', ...composite.children.flatMap(child => [nodeOf(child).height, nodeOf(child).rank])]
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

  const built = new Map<JsonValue, JsonValue>()
  const canonical = (value: JsonValue): JsonValue =>
    typeof value === 'object' && value !== null ? (built.get(value) ?? value) : value
  for (const { value, entries, children } of composites) {
    built.set(
      value,
      entries ? Object.fromEntries(entries.map(([name, member]) => [name, canonical(member)])) : children.map(canonical),
    )
  }
  return values.map(value => {
    const node = nodeOf(value)
    return { value: canonical(value), rank: `${node.height}.${node.rank}` }
  })
}

function compareNodes(x: Node, y: Node): number {
  return x.height - y.height || x.rank - y.rank
}

// The members an unordered value keeps: a member holding an empty list is absent.
function entriesOf(value: JsonValue): [string, JsonValue][] {
  if (!isJsonObject(value)) {
    return []
  }
  return Object.entries(value)
    .filter(([, member]) => !(Array.isArray(member) && member.length === 0))
    .sort(([x], [y]) => compareCodeUnits(x, y))
}
