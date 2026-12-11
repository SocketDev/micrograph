import { canonicalJson, compareCodeUnits } from '../util/canonical-json.js'
import { lastAtMost } from '../util/arrays.js'
import { shouldYieldEventLoop, yieldEventLoop } from '../util/yield.js'


export type GraphOverlayRule = 'O1' | 'O2' | 'O3' | 'O4'

export class GraphOverlayError extends Error {
  constructor(
    readonly rule: GraphOverlayRule,
    readonly overlay: string,
    readonly detail: string,
  ) {
    super(`${rule}: overlay ${overlay} ${detail}`)
  }
}

function unfit(name: string, detail: string): GraphOverlayError {
  return new GraphOverlayError('O2', name, detail)
}

async function readValues(
  name: string,
  values: unknown,
  textOf: ((value: unknown) => string) | undefined,
): Promise<unknown[]> {
  if (!Array.isArray(values) || values.length === 0) {
    throw unfit(name, 'has no values')
  }
  const listed: unknown[] = values
  return textOf ? graphValuesInOrder(name, listed, textOf) : listed
}

async function graphValuesInOrder(
  name: string,
  listed: unknown[],
  textOf: (value: unknown) => string,
): Promise<unknown[]> {
  let before: string | undefined
  for (const value of listed) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    let text: string
    try {
      text = textOf(value)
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
  | { entries: Value[] }
  | { at: number[]; values: Value[]; column: string }

export type GraphOverlayForm<Value = unknown> =
  | GraphColumnForm<Value>
  | GraphSparseForm<Value>

/** A form as written: each list a chunk root's position where it is long (§8). */
export type GraphWrittenForm =
  | {
      values: unknown[] | number
      column: string | number
      lengths?: number[] | number
    }
  | { at: number[] | number; entries: unknown[] | number }
  | { entries: unknown[] | number }
  | { at: number[] | number; values: unknown[] | number; column: string | number }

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

export function graphColumnWidth(values: number, sparse: boolean): number {
  return widthOf(sparse ? values : values + 1)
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
  return layOut(texts, text => valueOf.get(text))
}

/** As `layOutGraphOverlay`, each value given as its text. */
export function layOutGraphOverlayTexts(
  texts: readonly (string | undefined)[],
): Promise<GraphOverlayForm<string> | undefined> {
  return layOut(texts, text => text)
}

async function layOut<Value>(
  texts: readonly (string | undefined)[],
  valueOf: (text: string) => Value,
): Promise<GraphOverlayForm<Value> | undefined> {
  // Values are numbered as first listed, and sorted only where `values` is written.
  const listed = new Map<string, number>()
  const n = texts.length
  const indices = new Int32Array(n)
  const at: number[] = []
  const stated: number[] = []
  const runSymbols: number[] = []
  const lengths: number[] = []
  let last = -1
  for (let position = 0; position < n; position++) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    const text = texts[position]
    let index = -1
    if (text !== undefined) {
      index = listed.get(text) ?? listed.size
      if (index === listed.size) {
        listed.set(text, index)
      }
      at.push(last < 0 ? position : position - last)
      stated.push(index)
      last = position
    }
    indices[position] = index
    const run = lengths.length - 1
    if (runSymbols[run] === index) {
      lengths[run] = (lengths[run] ?? 0) + 1
    } else {
      runSymbols.push(index)
      lengths.push(1)
    }
  }
  const s = stated.length
  const k = listed.size
  if (s === 0) {
    return undefined
  }
  if (3 * k > s) {
    const distinct = [...listed.keys()]
    const entries = stated.map(index => valueOf(distinct[index] ?? ''))
    return s === n ? { entries } : { at, entries }
  }
  const r = runSymbols.length
  const columnWidth = widthOf(k + 1)
  const sizes = [
    n * columnWidth,
    r * (columnWidth + decimalDigits(n / r) + 1),
    s * (widthOf(k) + decimalDigits(n / s) + 1),
  ]
  const smallest = sizes.indexOf(Math.min(...sizes))
  // The default order compares code units.
  const sorted = [...listed.keys()].sort()
  const rank = new Int32Array(k)
  for (const [index, text] of sorted.entries()) {
    const first = listed.get(text)
    if (first !== undefined) {
      rank[first] = index
    }
  }
  const symbols = (of: ArrayLike<number>) => Int32Array.from(of, index => (index < 0 ? k : (rank[index] ?? k)))
  const values = sorted.map(valueOf)
  if (smallest === 0) {
    return { values, column: await symbolsOf(symbols(indices), k + 1) }
  }
  if (smallest === 1) {
    return { values, column: await symbolsOf(symbols(runSymbols), k + 1), lengths }
  }
  return { values, at, column: await symbolsOf(symbols(stated), k) }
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

/** `textOf` undefined, the caller checks the order of `values` as read. */
export async function readGraphOverlay(
  name: string,
  overlay: Record<string, unknown>,
  subjects: number,
  textOf: ((value: unknown) => string) | undefined,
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
      listed = await readValues(name, values, textOf)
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
    if (
      !Array.isArray(entries) ||
      values !== undefined ||
      column !== undefined ||
      lengths !== undefined
    ) {
      throw unfit(name, 'is in no form')
    }
    if (entries.length === 0 || entries.length !== subjects) {
      throw unfit(name, `has ${entries.length} entries for ${subjects} subjects`)
    }
    const listed: unknown[] = entries
    return {
      listed,
      valued: subjects,
      used: Array.from(listed.keys()),
      indexAt: position =>
        Number.isInteger(position) && position >= 0 && position < subjects ? position : -1,
      *positions() {
        yield* listed.keys()
      },
    }
  }
  const listed = await readValues(name, values, textOf)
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
  const { listed, indexAt } = await readGraphOverlay(name, overlay, subjects, canonicalJson)
  return position => listed[indexAt(position)]
}

export type MicroSBOMOverlayRule = GraphOverlayRule
export type MicroSBOMColumnForm<Value = unknown> = GraphColumnForm<Value>
export type MicroSBOMSparseForm<Value = unknown> = GraphSparseForm<Value>
export type MicroSBOMOverlayForm<Value = unknown> = GraphOverlayForm<Value>
export type MicroSBOMOverlayReading = GraphOverlayReading

export {
  GraphOverlayError as MicroSBOMOverlayError,
  layOutGraphOverlay as layOutMicroSBOMOverlay,
  readGraphOverlay as readMicroSBOMOverlay,
  readGraphOverlayForm as readMicroSBOMOverlayForm,
}
