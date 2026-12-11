import { graphNodeNamed } from './graph-layout.js'
import { graphFormFailure, graphFormOf, graphMemberKey } from './graph-spec.js'

import type { GraphLayout } from './graph-layout.js'
import type { GraphForm, GraphKind } from './graph-spec.js'

export type GraphRecord = {
  readonly kind: GraphKind
  readonly form: GraphForm
  readonly strings: readonly (string | undefined)[]
  // One list per slot of the form, its targets as the record gives them.
  readonly lists: readonly (readonly number[])[]
}

export type GraphRecordFailure = (rule: string, message: string) => never

export type GraphRecordReader = {
  readonly kind: string
  readonly form: string
  string(column: number): string
  optionalString(column: number): string | undefined
  one(slot: number): number
  optional(slot: number): number | undefined
  list(slot: number): number[]
}

export function graphRecordReader({
  kind,
  form,
  strings,
  lists,
}: GraphRecord): GraphRecordReader {
  return {
    kind: kind.name,
    form: form.name,
    string: column => strings[column] ?? '',
    optionalString: column => strings[column],
    one: slot => lists[slot]?.[0] ?? -1,
    optional: slot => lists[slot]?.[0],
    list: slot => [...(lists[slot] ?? [])],
  }
}

function isRecord(
  value: unknown,
): value is { readonly [name: string]: unknown } {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** A target its block holds no record at, as the record writes it. */
export type GraphUnboundTarget = { readonly slot: number; readonly to: number }

/**
 * Reads only the members the spec names, by their keys. Each target is a
 * position; one past its block is -1, and listed in `unbound`.
 */
export function parseGraphRecord(
  layout: GraphLayout,
  kind: GraphKind,
  position: number,
  refuseEmptyLists: boolean,
  fail: GraphRecordFailure,
  unbound?: GraphUnboundTarget[],
): GraphRecord {
  const { spec, starts, counts } = layout
  const { rules } = spec
  const record = layout.nodes[position]
  const where = () => graphNodeNamed(layout, position)
  if (!isRecord(record)) {
    return fail(rules.record, `${rules.record}: ${where()} is no JSON object`)
  }
  const { keys } = kind
  const has = (member: string) => graphMemberKey(keys, member) in record
  const isTrue = (member: string) => record[graphMemberKey(keys, member)] === true
  const form = graphFormOf(kind, has, isTrue)
  if (!form) {
    return fail(
      rules.form,
      `${rules.form}: ${where()} ${graphFormFailure(kind, has, isTrue)}`,
    )
  }
  const missing = (member: string): never =>
    fail(rules.member, `${rules.member}: ${where()} has no ${member} as its form gives it`)
  const strings: (string | undefined)[] = []
  const lists: (readonly number[])[] = form.slots.map(() => [])
  for (const step of form.parse) {
    if ('string' in step) {
      const field = kind.strings[step.string]
      if (!field) {
        continue
      }
      const value = record[field.key]
      if (value === undefined && field.optional) {
        strings[step.string] = undefined
      } else if (typeof value === 'string') {
        strings[step.string] = value
      } else {
        missing(field.name)
      }
      continue
    }
    const slot = form.slots[step.slot]
    if (!slot) {
      continue
    }
    const start = starts[slot.targetKind] ?? 0
    const count = counts[slot.targetKind] ?? 0
    const target = (entry: unknown): number => {
      if (typeof entry !== 'number' || !Number.isInteger(entry)) {
        return missing(slot.name)
      }
      if (entry >= 0 && entry < count) {
        return start + entry
      }
      if (!unbound) {
        return fail(
          rules.target,
          `${rules.target}: ${where()}'s ${slot.name} names no ${slot.target} at ${entry}`,
        )
      }
      unbound.push({ slot: step.slot, to: entry })
      return -1
    }
    const value: unknown = record[slot.key]
    if (slot.arity === 'one' || slot.arity === 'optional') {
      if (value === undefined && slot.arity === 'optional') {
        continue
      }
      lists[step.slot] = value === undefined ? missing(slot.name) : [target(value)]
      continue
    }
    if (value === undefined) {
      continue
    }
    if (!Array.isArray(value)) {
      missing(slot.name)
    }
    const entries: readonly unknown[] = Array.isArray(value) ? value : []
    if (refuseEmptyLists && entries.length === 0) {
      fail(rules.emptyList, `${rules.emptyList}: ${where()} has no ${slot.name}`)
    }
    lists[step.slot] = entries.map(target)
  }
  return { kind, form, strings, lists }
}
