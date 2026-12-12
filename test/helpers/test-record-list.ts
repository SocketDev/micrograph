import { isObject } from '../../src/format/document.js'
import { graphKindAt } from '../../src/graph/graph-builder.js'
import { graphBlockKeys, graphLayout } from '../../src/graph/graph-layout.js'
import { GRAPH_HEADER_MEMBERS } from '../../src/graph/graph-spec.js'
import { canonicalJson } from '../../src/util/canonical-json.js'

import type { GraphKind, GraphSpec } from '../../src/graph/graph-spec.js'

type Place = { readonly block: string; readonly at: number }

const LIST_MEMBERS = new Set(['at', 'entries', 'values', 'lengths', 'column'])

/**
 * A test document as one list of records tagged with their block's record
 * type (a chunk with the overlay block's), node records first, so a node's
 * list position is its number; each reference is the list position of the
 * record it names.
 */
export class RecordList {
  private readonly places = new Map<number, Place>()
  private readonly kinds = new Map<number, GraphKind>()

  constructor(
    private readonly spec: GraphSpec,
    private readonly list: readonly unknown[],
  ) {
    const counts = new Map<string, number>()
    const kindsByName = new Map(spec.kinds.map(kind => [kind.name, kind]))
    list.forEach((record, position) => {
      if (!isObject(record)) {
        throw new Error(`Record ${position} is no object`)
      }
      const type = record['type']
      const kind = kindsByName.get(String(type))
      const block =
        kind?.blockKey ??
        (type === spec.declarations.name
          ? spec.declarations.key
          : type !== spec.overlays.name
            ? undefined
            : 'scope' in record
              ? spec.overlays.key
              : spec.chunks.key)
      if (block === undefined) {
        throw new Error(`Record ${position} has type ${String(type)}`)
      }
      const at = counts.get(block) ?? 0
      counts.set(block, at + 1)
      this.places.set(position, { block, at })
      if (kind !== undefined) {
        this.kinds.set(position, kind)
      }
    })
  }

  /** Where a list position's record is laid out. */
  place(position: number): Place {
    const place = this.places.get(position)
    if (place === undefined) {
      throw new Error(`No record at ${position}`)
    }
    return place
  }

  document(): { [member: string]: unknown } {
    const blocks = new Map<string, unknown[]>()
    this.list.forEach((record, position) => {
      if (!isObject(record)) {
        return
      }
      const { block } = this.place(position)
      const records = blocks.get(block) ?? []
      blocks.set(block, records)
      const kind = this.kinds.get(position)
      records.push(
        kind !== undefined
          ? this.node(kind, record)
          : block === this.spec.declarations.key
            ? this.declaration(record)
            : block === this.spec.chunks.key
              ? this.chunk(record)
              : this.overlay(record),
      )
    })
    const doc: { [member: string]: unknown } = {
      spec: this.spec.name,
      version: this.spec.version,
    }
    for (const key of graphBlockKeys(this.spec)) {
      const records = blocks.get(key)
      if (records !== undefined) {
        doc[key] = records
      }
    }
    return doc
  }

  private local(position: unknown): unknown {
    return typeof position === 'number' && this.places.has(position)
      ? this.place(position).at
      : position
  }

  private node(kind: GraphKind, record: { readonly [name: string]: unknown }) {
    const targets = new Set(kind.forms.flatMap(form => form.slots.map(slot => slot.name)))
    const out: { [member: string]: unknown } = {}
    for (const [name, value] of Object.entries(record)) {
      if (name === 'type') {
        continue
      }
      out[kind.keys.get(name) ?? name] = !targets.has(name)
        ? value
        : Array.isArray(value)
          ? value.map(entry => this.local(entry))
          : this.local(value)
    }
    return out
  }

  private declaration(record: { readonly [name: string]: unknown }) {
    const keys = this.spec.declarations.keys
    const out: { [member: string]: unknown } = {}
    for (const [member, value] of Object.entries(record)) {
      if (member !== 'type') {
        out[keys.get(member) ?? member] =
          member === 'uses' && Array.isArray(value) ? value.map(use => this.local(use)) : value
      }
    }
    return out
  }

  private chunk(record: { readonly [name: string]: unknown }) {
    const keys = this.spec.chunks.keys
    const name = record['name']
    const value = record['value']
    const holdsChunks = typeof name === 'string' && name.endsWith('/chunks')
    const out: { [member: string]: unknown } = {}
    for (const [member, entry] of Object.entries(record)) {
      if (member !== 'type') {
        out[keys.get(member) ?? member] = member === 'declaration' ? this.local(entry) : entry
      }
    }
    if (holdsChunks && Array.isArray(value)) {
      out[keys.get('value') ?? 'value'] = value.map(entry => this.local(entry))
    }
    return out
  }

  private overlay(record: { readonly [name: string]: unknown }) {
    const keys = this.spec.overlays.keys
    const out: { [member: string]: unknown } = {}
    for (const [member, value] of Object.entries(record)) {
      if (member === 'type') {
        continue
      }
      out[keys.get(member) ?? member] =
        member === 'scope' && Array.isArray(value)
          ? value.map(step => this.local(step))
          : member === 'declaration' || LIST_MEMBERS.has(member)
            ? this.local(value)
            : value
    }
    return out
  }
}

/** The micrograph a record list lays out. */
export function laidOut(spec: GraphSpec, list: readonly unknown[]): { [member: string]: unknown } {
  return new RecordList(spec, list).document()
}

/** A record list laid out, or a document as it is. */
export function documentOf(spec: GraphSpec, doc: unknown): unknown {
  return Array.isArray(doc) ? laidOut(spec, doc) : doc
}

/** A document's node records as a record list, each tagged with its kind. */
export function nodeListOf(spec: GraphSpec, doc: unknown): Record<string, unknown>[] {
  const layout = graphLayout(spec, doc)
  if ('rule' in layout || !isObject(doc)) {
    throw new Error('The document is laid out otherwise than §3 gives')
  }
  const { starts } = layout
  const list: Record<string, unknown>[] = []
  for (const index of spec.blocks) {
    const kind = graphKindAt(spec, index)
    const block = doc[kind.blockKey]
    const names = new Map([...kind.keys].map(([name, key]) => [key, name]))
    const slots = new Map(
      kind.forms.flatMap(form => form.slots.map(slot => [slot.name, slot.targetKind] as const)),
    )
    for (const record of Array.isArray(block) ? block : []) {
      if (!isObject(record)) {
        throw new Error(`A ${kind.name} is no object`)
      }
      const named: Record<string, unknown> = { type: kind.name }
      for (const [key, value] of Object.entries(record)) {
        const name = names.get(key) ?? key
        const target = slots.get(name)
        const start = target === undefined ? undefined : starts[target]
        named[name] =
          start === undefined
            ? value
            : Array.isArray(value)
              ? value.map(entry => (typeof entry === 'number' ? start + entry : entry))
              : typeof value === 'number'
                ? start + value
                : value
      }
      list.push(named)
    }
  }
  return list
}

/** The text a writer gives for a document or a record list it lays out. */
export function writtenText(spec: GraphSpec, doc: unknown): string {
  const laid = documentOf(spec, doc)
  if (!isObject(laid)) {
    throw new Error('The document is no object')
  }
  const blocks = Object.entries(laid).flatMap(([key, records]) =>
    GRAPH_HEADER_MEMBERS.some(member => member === key) || !Array.isArray(records)
      ? []
      : [`,${JSON.stringify(key)}:[${records.map(canonicalJson).join(',')}]`],
  )
  return `{"spec":${JSON.stringify(laid['spec'])},"version":${JSON.stringify(laid['version'])}${blocks.join('')}}`
}
