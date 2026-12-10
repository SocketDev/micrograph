import { describe, expect, it } from 'vitest'

import atlasJson from '../testing/test-atlas-spec.json' with { type: 'json' }
import { compileGraphSpec } from './graph-spec.js'
import { validateGraph } from './graph-validate.js'

const ATLAS = compileGraphSpec(atlasJson)

const HEADER = { is: 'atlas-header', format: 'atlas', version: 1 }

// Two routes of one region from A through B; the second detours from B to
// a stop at C, past which nothing is mapped.
function atlas(): Record<string, unknown>[] {
  return [
    HEADER,
    { is: 'place', code: 'A' },
    { is: 'place', code: 'B' },
    { is: 'place', code: 'C' },
    { is: 'stop', place: 3, unmapped: true },
    { is: 'stop', place: 2, next: [4] },
    { is: 'stop', place: 1, next: [5] },
    { is: 'stop', place: 3 },
    { is: 'detour', skip: 5, take: 7 },
    { is: 'route', label: 'main', starts: [6] },
    { is: 'route', label: 'alt', starts: [6], detours: [8] },
    { is: 'region', name: 'north', routes: [9, 10] },
    { is: 'map', title: 't', regions: [11] },
  ]
}

function changed(
  at: number,
  record: Record<string, unknown>,
): Record<string, unknown>[] {
  const doc = atlas()
  doc[at] = record
  return doc
}

describe('validating a document against a spec of its own', () => {
  it('finds nothing wrong with a document that keeps its rules', async () => {
    expect(await validateGraph(ATLAS, atlas())).toEqual([])
  })

  it.each([
    [
      'a header of another format',
      changed(0, { ...HEADER, format: 'other' }),
      [{ rule: 'A0', at: 0, detail: "the header's format is not atlas" }],
    ],
    [
      'an unmapped stop that goes on',
      changed(4, { is: 'stop', place: 3, unmapped: true, next: [1] }),
      [
        {
          rule: 'A4',
          at: 4,
          detail:
            'A4: record 4 is unmapped only as a place stop with no next',
        },
        { rule: 'A3', at: 5, detail: 'next names no stop at 4' },
      ],
    ],
    [
      'a stop that names a route',
      changed(5, { is: 'stop', place: 9, next: [4] }),
      [{ rule: 'A3', at: 5, detail: 'place names no place at 9' }],
    ],
    [
      'a map with no region',
      changed(12, { is: 'map', title: 't', regions: [] }),
      [
        { rule: 'A10', at: 12, detail: 'the map has no region' },
        { rule: 'A5', at: 12, detail: 'regions is empty' },
        { rule: 'A9', at: 1, detail: 'not reachable from a map' },
        { rule: 'A9', at: 2, detail: 'not reachable from a map' },
        { rule: 'A9', at: 3, detail: 'not reachable from a map' },
        { rule: 'A9', at: 4, detail: 'not reachable from a map' },
        { rule: 'A9', at: 5, detail: 'not reachable from a map' },
        { rule: 'A9', at: 6, detail: 'not reachable from a map' },
        { rule: 'A9', at: 7, detail: 'not reachable from a map' },
        { rule: 'A9', at: 8, detail: 'not reachable from a map' },
        { rule: 'A9', at: 9, detail: 'not reachable from a map' },
        { rule: 'A9', at: 10, detail: 'not reachable from a map' },
        { rule: 'A9', at: 11, detail: 'not reachable from a map' },
      ],
    ],
    [
      'a stop that names a later one',
      changed(5, { is: 'stop', place: 2, next: [7] }),
      [
        { rule: 'A13', at: 5, detail: 'next names the later record 7' },
        { rule: 'A9', at: 4, detail: 'not reachable from a map' },
      ],
    ],
    [
      'a detour that takes the stop it skips',
      changed(8, { is: 'detour', skip: 5, take: 5 }),
      [
        {
          rule: 'A11',
          at: 10,
          detail: 'two detours of the route share a skip, or a take is a skip',
        },
        { rule: 'A9', at: 7, detail: 'not reachable from a map' },
      ],
    ],
    [
      'two equal routes',
      changed(10, { is: 'route', label: 'main', starts: [6] }),
      [
        { rule: 'A9', at: 7, detail: 'not reachable from a map' },
        { rule: 'A9', at: 8, detail: 'not reachable from a map' },
        { rule: 'A8', at: 10, detail: 'equal to record 9' },
      ],
    ],
    [
      'a place no stop is at',
      [...atlas().slice(0, 4), { is: 'place', code: 'D' }].concat(
        atlas()
          .slice(4)
          .map(record => shifted(record)),
      ),
      [{ rule: 'A9', at: 4, detail: 'not reachable from a map' }],
    ],
  ])('reports %s', async (_, doc, problems) => {
    expect(await validateGraph(ATLAS, doc)).toEqual(problems)
  })

  it('stops at a record missing a member, under a rule of its own', async () => {
    const spec = compileGraphSpec({
      ...atlasJson,
      rules: { ...atlasJson.rules, member: 'A14' },
    })
    expect(
      await validateGraph(spec, changed(12, { is: 'map', regions: [11] })),
    ).toEqual([
      {
        rule: 'A14',
        at: 12,
        detail: 'Record 12 has no title as its form gives it',
      },
    ])
  })
})

describe('later records within a cycle', () => {
  it('may be named over every edge the spec lets a cycle name', async () => {
    const near = { kind: 'region', slot: 'near', within: 'cycle' }
    const withNear = (forward: readonly unknown[]) =>
      compileGraphSpec({
        ...atlasJson,
        kinds: atlasJson.kinds.map(kind =>
          kind.name === 'region'
            ? {
                ...kind,
                slots: [
                  ...kind.slots,
                  { role: 'near', arity: 'set', target: 'region' },
                ],
              }
            : kind,
        ),
        cycles: {
          ...atlasJson.cycles,
          through: [
            ...atlasJson.cycles.through,
            { kind: 'region', slot: 'near' },
          ],
        },
        references: { ...atlasJson.references, forward },
      })
    const doc = [
      HEADER,
      { is: 'place', code: 'A' },
      { is: 'stop', place: 1 },
      { is: 'route', label: 'main', starts: [2] },
      { is: 'route', label: 'alt', starts: [2] },
      { is: 'region', name: 'north', routes: [3], near: [6] },
      { is: 'region', name: 'south', routes: [4], near: [5] },
      { is: 'map', title: 't', regions: [5, 6] },
    ]
    const forward = atlasJson.references.forward
    expect(await validateGraph(withNear([...forward, near]), doc)).toEqual([])
    expect(await validateGraph(withNear([near, ...forward]), doc)).toEqual([])
    const oneWay = doc.map((record, at) =>
      at === 6 ? { is: 'region', name: 'south', routes: [4] } : record,
    )
    expect(await validateGraph(withNear([near, ...forward]), oneWay)).toEqual([
      { rule: 'A13', at: 5, detail: 'near names the later record 6' },
    ])
  })
})

function shifted(record: Record<string, unknown>): Record<string, unknown> {
  return Object.fromEntries(
    Object.entries(record).map(([name, value]) => [
      name,
      name === 'is' || name === 'label' || name === 'name' || name === 'title'
        ? value
        : typeof value === 'number'
          ? value + (value >= 4 ? 1 : 0)
          : Array.isArray(value)
            ? value.map(entry => entry + (entry >= 4 ? 1 : 0))
            : value,
    ]),
  )
}
