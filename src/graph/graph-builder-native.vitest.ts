import { describe, expect, it } from 'vitest'

import { graphInputForm, graphInputKind } from './graph-builder.js'
import { GraphRecordError } from './graph-validate.js'
import { ATLAS, atlasStore } from '../testing/test-atlas-docs.js'
import { NATIVE } from '../testing/test-query.js'
import { below, random } from '../testing/test-scenarios.js'

import type { GraphBuilderInput } from './graph-builder.js'
import type { NativeBuilder } from '../query/graph-query-native.js'
import type { Random } from '../testing/test-scenarios.js'
import type { AtlasNodeInput } from '../testing/test-atlas.generated.js'

type Input = AtlasNodeInput<string>
type Outcome = { readonly nodes: number[] } | { readonly refused: string }

function refusalOf(error: unknown): string {
  if (error instanceof GraphRecordError) {
    return `record:${error.rule}\n${error.message}`
  }
  return error instanceof Error ? `error:\n${error.message}` : String(error)
}

async function commitTs(
  store: ReturnType<typeof atlasStore>,
  inputs: readonly Input[],
): Promise<Outcome> {
  try {
    const batch = store.batch()
    const refs = inputs.map(input => batch.add(input))
    const resolve = await batch.commit()
    return { nodes: refs.map(ref => resolve(ref)) }
  } catch (error) {
    return { refused: refusalOf(error) }
  }
}

function encoded(inputs: readonly GraphBuilderInput[]): { rows: Int32Array; text: string } {
  const rows: number[] = []
  const text: string[] = []
  for (const fields of inputs) {
    const kind = graphInputKind(ATLAS, fields)
    const form = graphInputForm(ATLAS, kind, fields)
    rows.push(kind.index, form.index)
    for (const { name } of kind.strings) {
      const value = fields[name]
      rows.push(typeof value === 'string' ? value.length : -1)
      if (typeof value === 'string') text.push(value)
    }
    for (const slot of form.slots) {
      const value = fields[slot.name]
      const listed = Array.isArray(value) ? value : value === undefined ? [] : [value]
      rows.push(listed.length)
      for (const target of listed) {
        if (typeof target !== 'number') {
          throw new Error(`A ${slot.name} target is not a node`)
        }
        rows.push(target)
      }
    }
  }
  return { rows: Int32Array.from(rows), text: text.join('') }
}

function commitNative(store: NativeBuilder, inputs: readonly Input[]): Outcome {
  let batch: { rows: Int32Array; text: string }
  try {
    batch = encoded(inputs)
  } catch (error) {
    return { refused: refusalOf(error) }
  }
  try {
    return { nodes: Array.from(store.commit(batch.rows, batch.text)) }
  } catch (error) {
    return { refused: error instanceof Error ? error.message : String(error) }
  }
}

async function written(store: ReturnType<typeof atlasStore>): Promise<string[]> {
  const records: string[] = []
  for await (const { block, text } of store.records()) {
    records.push(`${block} ${text}`)
  }
  return records
}

function at<T>(list: readonly T[], index: number): T {
  const found = list[index]
  if (found === undefined) {
    throw new Error(`No item ${index}`)
  }
  return found
}

function pick<T>(next: Random, list: readonly T[]): T {
  return at(list, below(next, list.length))
}

function some(next: Random, refs: readonly number[]): number[] {
  return refs.filter(() => below(next, 3) === 0)
}

function shuffled<T>(next: Random, list: readonly T[]): T[] {
  const result = [...list]
  for (let index = result.length - 1; index > 0; index--) {
    const other = below(next, index + 1)
    ;[result[index], result[other]] = [at(result, other), at(result, index)]
  }
  return result
}

function refs(count: number, from = 0): number[] {
  return Array.from({ length: count }, (_, at) => ~(from + at))
}

function stops(
  next: Random,
  places: readonly number[],
  count: number,
  stored: readonly number[],
): Input[] {
  const local = refs(count)
  return local.map(() =>
    below(next, 4) === 0
      ? { of: 'stop', unmapped: true, place: pick(next, places) }
      : {
          of: 'stop',
          place: pick(next, places),
          next: [...some(next, local), ...some(next, stored)],
        },
  )
}

function permuted(next: Random, inputs: readonly Input[]): Input[] {
  const order = shuffled(
    next,
    inputs.map((_, at) => at),
  )
  const moved = new Map(order.map((from, to) => [~from, ~to]))
  return order.map(from => {
    const input = at(inputs, from)
    if (input.of !== 'stop' || input.next === undefined) {
      return input
    }
    const targets = shuffled(
      next,
      input.next.map(target => moved.get(target) ?? target),
    )
    return { ...input, next: [...targets, ...targets.slice(0, 1)] }
  })
}

// Cycles through regions and routes carry strings.
function transfers(next: Random, stored: readonly number[]): Input[] {
  const [count, routes, regions, detours] = [
    1 + below(next, 4),
    1 + below(next, 3),
    1 + below(next, 2),
    below(next, 3),
  ]
  const stopRefs = refs(count)
  const routeRefs = refs(routes, count)
  const regionRefs = refs(regions, count + routes)
  const detourRefs = refs(detours, count + routes + regions)
  return [
    ...stopRefs.map((): Input => ({
      of: 'stop',
      region: pick(next, regionRefs),
      next: [...some(next, stopRefs), ...some(next, stored)],
    })),
    ...routeRefs.map((): Input => ({
      of: 'route',
      label: pick(next, ['r', 's']),
      starts: some(next, stopRefs),
      detours: some(next, detourRefs),
    })),
    ...regionRefs.map((): Input => ({
      of: 'region',
      name: pick(next, ['north', 'Ø']),
      routes: some(next, routeRefs),
    })),
    ...detourRefs.map((): Input => ({
      of: 'detour',
      skip: pick(next, stopRefs),
      take: pick(next, stopRefs),
    })),
  ]
}

function* rounds(seed: number): Generator<Input[], void, readonly number[]> {
  const next = random(seed)
  const places = yield ['A', 'Ø', '\u{1F30D}'].map((code): Input => ({
    of: 'place',
    code,
  }))
  const first = stops(next, places, 2 + below(next, 7), [])
  const stored = yield first
  yield permuted(next, first)
  const mixed = yield stops(next, places, 1 + below(next, 6), stored)
  const all = [...new Set([...stored, ...mixed])]
  yield transfers(next, all)
  const detours = Array.from({ length: below(next, 3) }, (): Input => ({
    of: 'detour',
    skip: pick(next, all),
    take: pick(next, all),
  }))
  yield [
    ...detours,
    {
      of: 'route',
      label: 'r',
      starts: some(next, all),
      detours: refs(detours.length),
    },
  ]
}

describe('the native builder', () => {
  it.for(Array.from({ length: 200 }, (_, seed) => seed + 1))(
    'gives the nodes the TS builder gives, seed %i',
    async seed => {
      const ts = atlasStore()
      const native = new NATIVE.NativeBuilder(new NATIVE.NativeSpec(ATLAS.source))
      const run = rounds(seed)
      let nodes: readonly number[] = []
      for (let round = run.next(nodes); !round.done; round = run.next(nodes)) {
        const expected = await commitTs(ts, round.value)
        expect(commitNative(native, round.value)).toEqual(expected)
        expect(native.size).toBe(ts.size)
        nodes = 'nodes' in expected ? expected.nodes : []
      }
    },
  )

  it('leaves each store as it was when a root is refused', async () => {
    const ts = atlasStore()
    const native = new NATIVE.NativeBuilder(new NATIVE.NativeSpec(ATLAS.source))
    const places: Input[] = [{ of: 'place', code: 'P' }]
    const ring: Input[] = [
      { of: 'place', code: 'Q' },
      { of: 'stop', place: ~0, next: [~2] },
      { of: 'stop', place: ~0, next: [~1] },
      { of: 'route', label: 'L', starts: [~1] },
      { of: 'region', name: 'R', routes: [~3] },
      { of: 'map', title: 'M', regions: [~4] },
    ]
    const refused: Input[] = [...ring, { of: 'map', title: 'N', regions: [] }]
    const fresh = atlasStore()
    await commitTs(fresh, places)
    const expected = await commitTs(fresh, ring)
    const stores = [
      { commit: (inputs: readonly Input[]) => commitTs(ts, inputs), size: () => ts.size },
      {
        commit: (inputs: readonly Input[]) => Promise.resolve(commitNative(native, inputs)),
        size: () => native.size,
      },
    ]
    for (const { commit, size } of stores) {
      const placed = await commit(places)
      expect(await commit(refused)).toEqual({
        refused: 'record:A10\nA10: the map has no region',
      })
      expect(size()).toBe(1)
      expect(await commit(places)).toEqual(placed)
      expect(await commit(ring)).toEqual(expected)
    }
    expect(ts.size).toBe(fresh.size)
    expect(native.size).toBe(fresh.size)
    expect(await written(ts)).toEqual(await written(fresh))
  })

  it('reuses the nodes of a refused cycle as a fresh store would', async () => {
    const refused: Input[] = [
      { of: 'place', code: 'Q' },
      { of: 'stop', place: ~0, next: [~2] },
      { of: 'stop', place: ~0, next: [~1] },
      { of: 'map', title: 'M', regions: [] },
    ]
    const fill: Input[] = [
      { of: 'place', code: 'F' },
      { of: 'stop', place: ~0, unmapped: true },
    ]
    const run = async (commit: (inputs: readonly Input[]) => Promise<Outcome>) => {
      const filled = await commit(fill)
      const [place = -1, stop = -1] = 'nodes' in filled ? filled.nodes : []
      return [
        filled,
        await commit([
          { of: 'stop', place, next: [~1, stop] },
          { of: 'stop', place, next: [~0] },
        ]),
      ]
    }
    const fresh = atlasStore()
    const expected = await run(inputs => commitTs(fresh, inputs))
    const ts = atlasStore()
    const native = new NATIVE.NativeBuilder(new NATIVE.NativeSpec(ATLAS.source))
    for (const commit of [
      (inputs: readonly Input[]) => commitTs(ts, inputs),
      (inputs: readonly Input[]) => Promise.resolve(commitNative(native, inputs)),
    ]) {
      expect('refused' in (await commit(refused))).toBe(true)
      expect(await run(commit)).toEqual(expected)
    }
    expect(await written(ts)).toEqual(await written(fresh))
  })

  it.for([false, true])(
    'reads repeated targets once (on a cycle: %s) as the TS builder does',
    async onCycle => {
      const ring: Input[] = [
        { of: 'stop', region: ~6 },
        { of: 'region', name: 'R', routes: [~4] },
      ]
      const detoured = (detours: number[]): Input[] => [
        { of: 'place', code: 'P' },
        { of: 'stop', place: ~0 },
        { of: 'stop', place: ~0, next: [~1] },
        { of: 'detour', skip: ~1, take: ~2 },
        { of: 'route', label: 'L', starts: [onCycle ? ~5 : ~1], detours },
        ...(onCycle ? ring : []),
      ]
      const expected = await commitTs(atlasStore(), detoured([~3]))
      expect('nodes' in expected).toBe(true)
      const native = new NATIVE.NativeBuilder(new NATIVE.NativeSpec(ATLAS.source))
      expect(await commitTs(atlasStore(), detoured([~3, ~3]))).toEqual(expected)
      expect(commitNative(native, detoured([~3, ~3]))).toEqual(expected)
    },
  )

  it.for(['a\ud800', '￿'])('refuses %j as the TS builder does', async code => {
    const inputs: Input[] = [{ of: 'place', code }]
    const expected = await commitTs(atlasStore(), inputs)
    const native = new NATIVE.NativeBuilder(new NATIVE.NativeSpec(ATLAS.source))
    expect('refused' in expected).toBe(true)
    expect(commitNative(native, inputs)).toEqual(expected)
  })
})
