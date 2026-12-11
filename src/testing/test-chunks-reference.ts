import { createHash } from 'node:crypto'

import { isObject } from '../format/document.js'
import { canonicalJson, compareCodeUnits } from '../util/canonical-json.js'

import type { GraphValueType } from '../graph/graph-spec.js'

const INLINE = 8
const INLINE_BYTES = 1024
const LEAF_BYTES = 16384
const CHUNK_MOST = 64
const BOUNDARY = 2 ** 28

type Unscoped = { readonly name: string; readonly value: unknown; readonly digest: string; readonly level: number }

class Held {
  constructor(readonly record: Unscoped) {}
}

function replaced(value: unknown, by: (held: Held) => unknown): unknown {
  if (value instanceof Held) {
    return by(value)
  }
  if (Array.isArray(value)) {
    return value.map(each => replaced(each, by))
  }
  if (isObject(value)) {
    return Object.fromEntries(Object.entries(value).map(([key, member]) => [key, replaced(member, by)]))
  }
  return value
}

function hashedText(value: unknown): string {
  return canonicalJson(replaced(value, held => held.record.digest))
}

function digestOf(value: unknown): string {
  if (value instanceof Held) {
    return value.record.digest
  }
  return createHash('sha256').update(hashedText(value)).digest('hex')
}

function bytesOf(value: unknown): number {
  return Buffer.byteLength(hashedText(value))
}

function cutValue(value: unknown): number {
  return Number.parseInt(digestOf(value).slice(0, 8), 16)
}

function levelOf(value: unknown): number {
  let level = 0
  replaced(value, held => {
    level = Math.max(level, held.record.level + 1)
    return held
  })
  return level
}

function pointerStep(name: string): string {
  return name.replaceAll('~', '~0').replaceAll('/', '~1')
}

/**
 * RS §8's writing of scoped records' lists and shared values: every body and chunk in RS §6's order,
 * then each scoped record (W11), as canonical JSON, positions counted from `start`.
 */
export class ReferenceWriter {
  readonly #pool = new Map<string, Unscoped>()
  readonly #scoped: unknown[] = []

  #record(name: string, value: unknown): Held {
    const digest = digestOf(value)
    const key = `${name}\u0000${digest}`
    const found = this.#pool.get(key) ?? { name, value, digest, level: levelOf(value) }
    this.#pool.set(key, found)
    return new Held(found)
  }

  #chunked(spot: readonly string[], elements: readonly unknown[], leaf: (chunk: unknown[]) => unknown): unknown {
    const total = elements.reduce<number>((sum, element) => sum + bytesOf(element), 0)
    if (elements.length <= INLINE || total <= INLINE_BYTES) {
      return leaf([...elements])
    }
    const name = spot.join('/')
    const split = (items: readonly unknown[], ends: (item: unknown, chunk: readonly unknown[]) => boolean): unknown[][] => {
      const chunks: unknown[][] = [[]]
      for (const [at, item] of items.entries()) {
        const chunk = chunks.at(-1) ?? []
        chunk.push(item)
        if (ends(item, chunk) && at < items.length - 1) {
          chunks.push([])
        }
      }
      return chunks
    }
    const byBytes = (item: unknown, chunk: readonly unknown[]) =>
      cutValue(item) < bytesOf(item) * 2 ** 20 ||
      chunk.reduce<number>((sum, each) => sum + bytesOf(each), 0) >= LEAF_BYTES
    const byCount = (item: unknown, chunk: readonly unknown[]) =>
      cutValue(item) < BOUNDARY || chunk.length === CHUNK_MOST
    let level = split(elements, byBytes).map(chunk => this.#record(`${name}/chunk`, leaf(chunk)))
    while (level.length > 1) {
      level = split(level, byCount).map(chunk => this.#record(`${name}/chunks`, chunk))
    }
    const [root] = level
    return root
  }

  #value(type: GraphValueType, value: unknown, spot: readonly string[]): unknown {
    switch (type.type) {
      case 'shared':
        return this.#record(type.name, this.#value(type.value, value, [type.name, 'value']))
      case 'ref':
        return this.#value(type.value, value, spot)
      case 'list':
        return Array.isArray(value)
          ? this.#chunked(
              spot,
              value.map(item => this.#value(type.items, item, [...spot, ''])),
              chunk => chunk,
            )
          : value
      case 'map':
        return isObject(value)
          ? Object.fromEntries(
              Object.entries(value).map(([key, member]) => [key, this.#value(type.values, member, [...spot, ''])]),
            )
          : value
      case 'object':
        return isObject(value)
          ? Object.fromEntries(
              Object.entries(value).map(([key, member]) => {
                const below = type.properties.get(key)
                return [key, below ? this.#value(below, member, [...spot, pointerStep(key)]) : member]
              }),
            )
          : value
      default:
        return value
    }
  }

  /** Adds a scoped record, its `column` given as a list of symbols, its values as read. */
  scoped(record: ReferenceRecord, type: GraphValueType): void {
    const { name, at, entries, values, lengths, column } = record
    const list = (member: string, items: readonly unknown[] | undefined) =>
      items && this.#chunked([name, member], items, chunk => chunk)
    const subjectValues = (items: readonly unknown[] | undefined) =>
      items?.map(item => this.#value(type, item, [name, 'value']))
    this.#scoped.push({
      ...record,
      at: list('at', at),
      entries: list('entries', subjectValues(entries)),
      values: list('values', subjectValues(values)),
      lengths: list('lengths', lengths),
      column: column && this.#chunked([name, 'column'], column, chunk => chunk.join('')),
    })
  }

  records(start: number): { readonly unscoped: string[]; readonly scoped: string[] } {
    const positions = new Map<Unscoped, number>()
    const written = (value: unknown) =>
      canonicalJson(
        replaced(value, held => positions.get(held.record) ?? Number.NaN),
      )
    const unscoped = [...this.#pool.values()]
    const lines: string[] = []
    const levels = Math.max(-1, ...unscoped.map(record => record.level))
    for (let level = 0; level <= levels; level++) {
      const ordered = unscoped
        .filter(record => record.level === level)
        .map(record => ({ record, text: written(record.value) }))
        .sort((a, b) => compareCodeUnits(a.record.name, b.record.name) || compareCodeUnits(a.text, b.text))
      for (const { record } of ordered) {
        positions.set(record, start + lines.length)
        lines.push(written({ name: record.name, type: 'overlay', value: record.value }))
      }
    }
    return { unscoped: lines, scoped: this.#scoped.map(written) }
  }
}

export type ReferenceRecord = {
  readonly name: string
  readonly scope: readonly number[]
  readonly subjects: number
  readonly type: 'overlay'
  readonly at?: readonly number[]
  readonly entries?: readonly unknown[]
  readonly values?: readonly unknown[]
  readonly lengths?: readonly number[]
  readonly column?: readonly string[]
}
