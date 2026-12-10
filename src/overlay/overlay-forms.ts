import {
  canonicalJson,
  canonicalJsonOfTexts,
  compareCodeUnits,
} from '../util/canonical-json.js'
import { lastAtMost } from '../util/arrays.js'
import { RICH_SBOM_SPEC } from '../format/document.js'
import { shouldYieldEventLoop, yieldEventLoop } from '../util/yield.js'

import type { GraphSpec } from '../graph/graph-spec.js'

export type GraphOverlayRule = 'O1' | 'O2' | 'O3' | 'O4'

export class GraphOverlayError extends Error {
  constructor(
    readonly rule: GraphOverlayRule,
    readonly overlay: string,
    detail: string,
  ) {
    super(`${rule}: overlay ${overlay} ${detail}`)
  }
}

function unfit(name: string, detail: string): GraphOverlayError {
  return new GraphOverlayError('O2', name, detail)
}

async function readValues(name: string, values: unknown): Promise<unknown[]> {
  if (!Array.isArray(values) || values.length === 0) {
    throw unfit(name, 'has no values')
  }
  const listed: unknown[] = values
  let before: string | undefined
  for (const value of listed) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    let text: string
    try {
      text = canonicalJson(value)
    } catch {
      throw new GraphOverlayError('O3', name, 'has a value JSON cannot hold')
    }
    if (before !== undefined && compareCodeUnits(before, text) >= 0) {
      throw new GraphOverlayError(
        'O3',
        name,
        'has values out of order or repeated',
      )
    }
    before = text
  }
  return listed
}

export type GraphColumnForm<Value = unknown> = {
  values: Value[]
  column: string
  lengths?: number[]
}

export type GraphSparseForm<Value = unknown> =
  | { at: number[]; entries: Value[] }
  | { at: number[]; values: Value[]; column: string }

export type GraphOverlayForm<Value = unknown> =
  | GraphColumnForm<Value>
  | GraphSparseForm<Value>

const DIGITS = '0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ'
const BASE = DIGITS.length
const DIGIT_OF = (() => {
  const of = new Int8Array(128).fill(-1)
  for (let index = 0; index < BASE; index++) {
    of[DIGITS.charCodeAt(index)] = index
  }
  return of
})()

function widthOf(symbols: number): number {
  let width = 1
  for (let reach = BASE; reach < symbols; reach *= BASE) {
    width++
  }
  return width
}

function decimalDigits(x: number): number {
  return String(Math.floor(x)).length
}

async function symbolsOf(
  indices: ArrayLike<number>,
  symbols: number,
): Promise<string> {
  const width = widthOf(symbols)
  const parts: string[] = []
  for (let at = 0; at < indices.length; at++) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    let index = indices[at] ?? 0
    let symbol = ''
    for (let digit = 0; digit < width; digit++) {
      symbol = DIGITS.charAt(index % BASE) + symbol
      index = Math.floor(index / BASE)
    }
    parts.push(symbol)
  }
  return parts.join('')
}

export function layOutGraphOverlay(
  texts: readonly (string | undefined)[],
  valueOf: ReadonlyMap<string, unknown>,
): Promise<GraphOverlayForm | undefined> {
  return layOut(texts, valueOf.keys(), text => valueOf.get(text))
}

export function layOutGraphOverlayTexts(
  texts: readonly (string | undefined)[],
  distinct: Iterable<string>,
): Promise<GraphOverlayForm<string> | undefined> {
  return layOut(texts, distinct, text => text)
}

async function layOut<Value>(
  texts: readonly (string | undefined)[],
  distinct: Iterable<string>,
  valueOf: (text: string) => Value,
): Promise<GraphOverlayForm<Value> | undefined> {
  const sorted = [...distinct].sort(compareCodeUnits)
  const indexOf = new Map(sorted.map((text, index) => [text, index]))
  const n = texts.length
  const none = sorted.length
  const indices = new Int32Array(n)
  const at: number[] = []
  const stated: number[] = []
  const runSymbols: number[] = []
  const lengths: number[] = []
  let last = -1
  for (const [position, text] of texts.entries()) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    const index = text === undefined ? none : (indexOf.get(text) ?? -1)
    if (index < 0) {
      throw new Error('A value laid out without its text')
    }
    indices[position] = index
    if (index !== none) {
      at.push(last < 0 ? position : position - last)
      stated.push(index)
      last = position
    }
    const run = lengths.length - 1
    if (runSymbols[run] === index) {
      lengths[run] = (lengths[run] ?? 0) + 1
    } else {
      runSymbols.push(index)
      lengths.push(1)
    }
  }
  const s = stated.length
  const k = sorted.length
  if (s === 0) {
    return undefined
  }
  const values = () => sorted.map(valueOf)
  if (3 * k > s) {
    return {
      at,
      entries: stated.map(index => valueOf(sorted[index] ?? '')),
    }
  }
  const r = runSymbols.length
  const columnWidth = widthOf(k + 1)
  const sizes = [
    n * columnWidth,
    r * (columnWidth + decimalDigits(n / r) + 1),
    s * (widthOf(k) + decimalDigits(n / s) + 1),
  ]
  const smallest = sizes.indexOf(Math.min(...sizes))
  if (smallest === 0) {
    return { values: values(), column: await symbolsOf(indices, k + 1) }
  }
  if (smallest === 1) {
    return {
      values: values(),
      column: await symbolsOf(runSymbols, k + 1),
      lengths,
    }
  }
  return { values: values(), at, column: await symbolsOf(stated, k) }
}

export type GraphOverlayType = Pick<GraphSpec, 'typeMember' | 'overlayType'>

export function graphOverlayRecordText(
  type: GraphOverlayType,
  name: string,
  scope: readonly number[],
  subjects: number,
  form: GraphOverlayForm<string>,
): string {
  const list = (texts: readonly (number | string)[]) => `[${texts.join(',')}]`
  return canonicalJsonOfTexts({
    [type.typeMember]: JSON.stringify(type.overlayType),
    name: JSON.stringify(name),
    scope: list(scope),
    subjects: String(subjects),
    at: 'at' in form ? list(form.at) : undefined,
    column: 'column' in form ? JSON.stringify(form.column) : undefined,
    entries: 'entries' in form ? list(form.entries) : undefined,
    lengths: 'lengths' in form && form.lengths ? list(form.lengths) : undefined,
    values: 'values' in form ? list(form.values) : undefined,
  })
}

export function graphOverlayBodyText(
  type: GraphOverlayType,
  name: string,
  text: string,
): string {
  return canonicalJsonOfTexts({
    [type.typeMember]: JSON.stringify(type.overlayType),
    name: JSON.stringify(name),
    value: text,
  })
}

async function readSymbols(
  name: string,
  column: unknown,
  count: number,
  symbols: number,
): Promise<Uint8Array | Uint16Array | Uint32Array> {
  const width = widthOf(symbols)
  if (typeof column !== 'string' || column.length !== count * width) {
    throw unfit(name, `has a column that is not ${count} symbols of ${width}`)
  }
  const read =
    symbols <= 1 << 8
      ? new Uint8Array(count)
      : symbols <= 1 << 16
        ? new Uint16Array(count)
        : new Uint32Array(count)
  for (let at = 0, offset = 0; at < count; at++) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    let index = 0
    for (let digit = 0; digit < width; digit++) {
      const value = DIGIT_OF[column.charCodeAt(offset++)] ?? -1
      if (value < 0) {
        throw unfit(name, 'has a column with a non-digit')
      }
      index = index * BASE + value
    }
    if (index >= symbols) {
      throw unfit(name, `has no value ${index}`)
    }
    read[at] = index
  }
  return read
}

async function readPositions(
  name: string,
  at: unknown,
  subjects: number,
): Promise<Float64Array> {
  if (!Array.isArray(at) || at.length === 0) {
    throw unfit(name, 'has no positions')
  }
  const gaps: unknown[] = at
  const positions = new Float64Array(gaps.length)
  let position = -1
  for (const [k, gap] of gaps.entries()) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    if (
      typeof gap !== 'number' ||
      !Number.isInteger(gap) ||
      gap < (k ? 1 : 0)
    ) {
      throw unfit(name, `has a gap ${String(gap)}`)
    }
    position = k ? position + gap : gap
    if (position >= subjects) {
      throw unfit(name, `names subject ${position} of ${subjects}`)
    }
    positions[k] = position
  }
  return positions
}

/** A record's form as written, never expanded per subject. */
export type GraphOverlayReading = {
  readonly listed: readonly unknown[]
  readonly valued: number
  /** Each index into `listed` some subject has, in the order subjects first have it. */
  readonly used: readonly number[]
  indexAt(position: number): number
  positions(): Generator<number>
}

function firstUses(
  symbols: ArrayLike<number>,
  none: number,
): { used: number[]; valued: number } {
  const seen = new Uint8Array(none)
  const used: number[] = []
  let valued = 0
  for (let at = 0; at < symbols.length; at++) {
    const symbol = symbols[at] ?? none
    if (symbol !== none) {
      valued++
      if (!seen[symbol]) {
        seen[symbol] = 1
        used.push(symbol)
      }
    }
  }
  return { used, valued }
}

export async function readGraphOverlay(
  name: string,
  overlay: Record<string, unknown>,
  subjects: number,
): Promise<GraphOverlayReading> {
  const { values, column, lengths, at, entries } = overlay
  if (at !== undefined) {
    if (lengths !== undefined) {
      throw unfit(name, 'is in no form')
    }
    const positions = await readPositions(name, at, subjects)
    let listed: unknown[]
    let symbolAt: (k: number) => number
    let used: number[]
    if (entries !== undefined) {
      if (
        !Array.isArray(entries) ||
        values !== undefined ||
        column !== undefined ||
        entries.length !== positions.length
      ) {
        throw unfit(name, 'is in no form')
      }
      listed = entries
      symbolAt = k => k
      used = Array.from(listed.keys())
    } else {
      listed = await readValues(name, values)
      const read = await readSymbols(
        name,
        column,
        positions.length,
        listed.length,
      )
      symbolAt = k => read[k] ?? -1
      used = firstUses(read, listed.length).used
    }
    let hint = -1
    return {
      listed,
      valued: positions.length,
      used,
      indexAt: position => {
        const k = lastAtMost(positions, position, hint)
        if (k < 0 || positions[k] !== position) {
          return -1
        }
        hint = k
        return symbolAt(k)
      },
      *positions() {
        yield* positions
      },
    }
  }
  if (entries !== undefined) {
    throw unfit(name, 'is in no form')
  }
  const listed = await readValues(name, values)
  const none = listed.length
  if (lengths === undefined) {
    const read = await readSymbols(name, column, subjects, none + 1)
    return {
      listed,
      ...firstUses(read, none),
      indexAt: position => {
        const symbol = read[position] ?? none
        return symbol === none ? -1 : symbol
      },
      *positions() {
        for (let position = 0; position < read.length; position++) {
          if (read[position] !== none) {
            yield position
          }
        }
      },
    }
  }
  if (!Array.isArray(lengths) || lengths.length === 0) {
    throw unfit(name, 'has no run lengths')
  }
  const runs: unknown[] = lengths
  const read = await readSymbols(name, column, runs.length, none + 1)
  const starts = new Float64Array(runs.length + 1)
  let valued = 0
  for (const [run, length] of runs.entries()) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    const start = starts[run] ?? 0
    if (
      typeof length !== 'number' ||
      !Number.isInteger(length) ||
      length < 1 ||
      start + length > subjects ||
      (run > 0 && read[run - 1] === read[run])
    ) {
      throw unfit(name, `has a run ${String(length)}`)
    }
    starts[run + 1] = start + length
    valued += read[run] === none ? 0 : length
  }
  const end = starts[runs.length] ?? 0
  if (end !== subjects) {
    throw unfit(name, `has runs over ${end} of ${subjects} subjects`)
  }
  let hint = -1
  return {
    listed,
    valued,
    used: firstUses(read, none).used,
    indexAt: position => {
      const run = lastAtMost(starts, position, hint)
      if (run < 0) {
        return -1
      }
      hint = run
      const symbol = read[run] ?? none
      return symbol === none ? -1 : symbol
    },
    *positions() {
      for (let run = 0; run < read.length; run++) {
        const symbol = read[run]
        for (
          let position = starts[run] ?? 0;
          symbol !== none && position < (starts[run + 1] ?? 0);
          position++
        ) {
          yield position
        }
      }
    },
  }
}

export async function readGraphOverlayForm(
  name: string,
  overlay: Record<string, unknown>,
  subjects: number,
): Promise<(position: number) => unknown> {
  const { listed, indexAt } = await readGraphOverlay(name, overlay, subjects)
  return position => listed[indexAt(position)]
}

export type RichSBOMOverlayRule = GraphOverlayRule
export type RichSBOMColumnForm<Value = unknown> = GraphColumnForm<Value>
export type RichSBOMSparseForm<Value = unknown> = GraphSparseForm<Value>
export type RichSBOMOverlayForm<Value = unknown> = GraphOverlayForm<Value>
export type RichSBOMOverlayReading = GraphOverlayReading

export {
  GraphOverlayError as RichSBOMOverlayError,
  layOutGraphOverlay as layOutRichSBOMOverlay,
  layOutGraphOverlayTexts as layOutRichSBOMOverlayTexts,
  readGraphOverlay as readRichSBOMOverlay,
  readGraphOverlayForm as readRichSBOMOverlayForm,
}

export function richSBOMOverlayRecordText(
  name: string,
  scope: readonly number[],
  subjects: number,
  form: GraphOverlayForm<string>,
): string {
  return graphOverlayRecordText(RICH_SBOM_SPEC, name, scope, subjects, form)
}

export function richSBOMOverlayBodyText(name: string, text: string): string {
  return graphOverlayBodyText(RICH_SBOM_SPEC, name, text)
}
