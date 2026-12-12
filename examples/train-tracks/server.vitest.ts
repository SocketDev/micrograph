import { describe, expect, it } from 'vitest'

import { LAYOUT_TEXT, SPEC_TEXT, answer, startTrainTracks } from './server.js'

import type { Answer } from './server.js'

type Layout = { readonly p: readonly { readonly n: string }[]; readonly t: readonly { readonly c: string }[] }

function isLayout(value: unknown): value is Layout {
  return typeof value === 'object' && value !== null && 'p' in value && Array.isArray(value.p) && 't' in value && Array.isArray(value.t)
}

function layoutOf(text: string): Layout {
  const parsed: unknown = JSON.parse(text)
  if (!isLayout(parsed)) {
    throw new Error('No layout')
  }
  return parsed
}

function isPath(value: unknown): value is readonly [number, number, number] {
  return Array.isArray(value) && value.length === 3 && value.every(at => typeof at === 'number')
}

function valueOf(found: Answer, name: string, colour?: string): unknown {
  const run = found.runs.find(each => each.name === name && (colour === undefined || each.params?.['colour'] === colour))
  expect(run?.ok).toBe(true)
  return run?.value
}

function routes(found: Answer, text: string): Record<string, string[]> {
  const { p, t } = layoutOf(text)
  const pieces = found.blocks['p'] ?? 0
  const trains = found.blocks['t'] ?? 0
  const listed: Record<string, string[]> = {}
  const value = valueOf(found, 'route')
  for (const path of Array.isArray(value) ? value : []) {
    if (!isPath(path)) {
      throw new Error(`No ride subject ${JSON.stringify(path)}`)
    }
    const colour = t[path[1] - trains]?.c ?? '?'
    ;(listed[colour] ??= []).push(p[path[2] - pieces]?.n ?? '?')
  }
  return listed
}

function isNodes(value: unknown): value is { readonly nodes: readonly number[] } {
  return typeof value === 'object' && value !== null && 'nodes' in value && Array.isArray(value.nodes) && value.nodes.every(node => typeof node === 'number')
}

type Block = { readonly read: number; readonly edges: readonly unknown[] }

function isGraph(value: unknown): value is { readonly graphs: readonly (Block | { readonly source: number })[] } {
  return typeof value === 'object' && value !== null && 'graphs' in value && Array.isArray(value.graphs)
}

function names(found: Answer, text: string, value: unknown): string[] {
  const { p } = layoutOf(text)
  if (!isNodes(value)) {
    throw new Error(`No nodes ${JSON.stringify(value)}`)
  }
  return value.nodes.map(node => p[node - (found.blocks['p'] ?? 0)]?.n ?? '?')
}

const OUTER = ['O1', 'O2', 'O3', 'O4', 'O5', 'O6', 'O7', 'O8', 'O9', 'O10', 'O11', 'O12', 'O13', 'O14']
const INNER = ['I0', 'I1', 'I2', 'I3', 'I4', 'I5', 'I6', 'I7', 'I8', 'I9']

describe('the train tracks example', () => {
  it('gives each train of the default layout its own reading', async () => {
    const found = await answer(LAYOUT_TEXT)
    expect(found.problems).toEqual([])
    expect(routes(found, LAYOUT_TEXT)).toEqual({
      red: OUTER,
      blue: INNER,
      green: ['O13', 'O14', 'O1', 'O2', 'X1', 'I1', 'I2', 'I3', 'I4', 'I5', 'X2', 'O11', 'O12'],
      amber: ['O3', 'O4', 'O5', 'P1', 'O7', 'O8', 'O9', 'S1', 'S2'],
    })
    expect(names(found, LAYOUT_TEXT, valueOf(found, 'unused'))).toEqual([])
    expect(names(found, LAYOUT_TEXT, valueOf(found, 'alone', 'amber'))).toEqual(['S2', 'S1', 'P1'])
  })

  it('closes a loop in the reading and leaves a siding open', async () => {
    const found = await answer(LAYOUT_TEXT)
    const value = valueOf(found, 'reading')
    if (!isGraph(value)) {
      throw new Error('No graph')
    }
    const edges = value.graphs.flatMap(item => ('read' in item ? [item.edges.length] : []))
    expect(edges).toEqual([14, 10, 13, 8])
  })

  it('re-routes a train when its replacement goes', async () => {
    const straight = LAYOUT_TEXT.replace('{"c":"amber","r":[2,3],"s":[4]}', '{"c":"amber","r":[2],"s":[4]}').replace('    {"f":12,"t":1}\n', '').replace('{"f":7,"t":8},', '{"f":7,"t":8}')
    const found = await answer(straight)
    expect(found.problems).toEqual([])
    expect(routes(found, straight)['amber']).toEqual(['O3', 'O4', 'O5', 'P1', 'O7', 'O8', 'O9', 'O10', 'O11', 'O12', 'O13', 'O14', 'O1', 'O2'])
    expect(names(found, straight, valueOf(found, 'unused'))).toEqual(['S2', 'S1'])
  })

  it('reports broken rules by their ids', async () => {
    const shared = await answer(LAYOUT_TEXT.replace('{"f":4,"t":18}', '{"f":4,"t":4}'))
    expect(shared.ok).toBe(false)
    expect(shared.problems.map(problem => problem.rule)).toContain('T12')
    expect((await answer('{')).problems.map(problem => problem.rule)).toEqual(['JSON'])
  })

  it('serves the page and answers an edit', async () => {
    const server = await startTrainTracks()
    try {
      expect((await fetch(server.url)).status).toBe(200)
      const started: unknown = await (await fetch(new URL('api/start', server.url))).json()
      expect(started).toMatchObject({ spec: SPEC_TEXT, layout: LAYOUT_TEXT, queries: expect.any(Array) })
      const response = await fetch(new URL('api/document', server.url), { method: 'POST', body: LAYOUT_TEXT })
      const found: unknown = await response.json()
      expect(found).toMatchObject({ ok: true, problems: [] })
    } finally {
      await server.close()
    }
  })
})
