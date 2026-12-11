import { graphFormFailure, graphFormOf } from './graph-spec.js'

import type { GraphForm, GraphKind, GraphSpec } from './graph-spec.js'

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

/** Reads only the members the spec names; undefined for no node kind. */
export function parseGraphRecord(
  spec: GraphSpec,
  record: unknown,
  at: number,
  refuseEmptyLists: boolean,
  fail: GraphRecordFailure,
): GraphRecord | undefined {
  const { rules } = spec
  if (!isRecord(record)) {
    return fail(rules.record, `${rules.record}: record ${at} is no JSON object`)
  }
  const type = record[spec.typeMember]
  const index = typeof type === 'string' ? spec.kindIndex.get(type) : undefined
  const kind = index === undefined ? undefined : spec.kinds[index]
  if (!kind) {
    return undefined
  }
  const form = graphFormOf(
    kind,
    member => member in record,
    member => record[member] === true,
  )
  if (!form) {
    return fail(
      rules.form,
      `${rules.form}: record ${at} ${graphFormFailure(
        kind,
        member => member in record,
        member => record[member] === true,
      )}`,
    )
  }
  const missing = (member: string): never =>
    fail(rules.member, `Record ${at} has no ${member} as its form gives it`)
  const strings: (string | undefined)[] = []
  const lists: (readonly number[])[] = form.slots.map(() => [])
  for (const step of form.parse) {
    if ('string' in step) {
      const field = kind.strings[step.string]
      if (!field) {
        continue
      }
      const value = record[field.name]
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
    const value: unknown = record[slot.name]
    if (slot.arity === 'one' || slot.arity === 'optional') {
      if (value === undefined && slot.arity === 'optional') {
        continue
      }
      lists[step.slot] =
        typeof value === 'number' && Number.isInteger(value)
          ? [value]
          : missing(slot.name)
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
      fail(
        rules.emptyList,
        `${rules.emptyList}: record ${at} has no ${slot.name}`,
      )
    }
    lists[step.slot] = entries.map(entry =>
      typeof entry === 'number' && Number.isInteger(entry)
        ? entry
        : missing(slot.name),
    )
  }
  return { kind, form, strings, lists }
}
