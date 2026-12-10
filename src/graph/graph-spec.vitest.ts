import { describe, expect, it } from 'vitest'

import atlasJson from '../testing/test-atlas-spec.json' with { type: 'json' }
import {
  GraphSpecError,
  compileGraphSpec,
  compileOverlaySet,
  graphOverlayCheck,
} from './graph-spec.js'

describe('a spec', () => {
  it('names builder inputs by its own member', () => {
    expect(compileGraphSpec(atlasJson).inputTypeMember).toBe('of')
  })

  it('refuses a type member a kind also has', () => {
    for (const name of ['typeMember', 'inputTypeMember']) {
      for (const [member, kind] of [
        ['label', 'route'],
        ['next', 'stop'],
        ['unmapped', 'stop'],
      ]) {
        expect(() => compileGraphSpec({ ...atlasJson, [name]: member })).toThrow(
          new GraphSpecError(`Spec ${name}: is a member of ${kind}`),
        )
      }
    }
  })
})

describe('an overlay set', () => {
  const set = compileOverlaySet(
    {
      overlays: [
        { name: 'flag', value: { type: 'boolean' } },
        { name: 'names', value: { type: 'list', items: { type: 'string' } } },
        { name: 'raw', value: { type: 'json' } },
      ].map(overlay => ({
        ...overlay,
        subject: 'package',
        repeatable: false,
        merge: 'agree',
        written: true,
      })),
    },
    ['package'],
  )

  it('checks booleans, lists of a type, and any JSON value', () => {
    const flag = graphOverlayCheck(set, 'flag')
    expect([true, false].map(flag)).toEqual([true, true])
    expect([0, 'true', null].map(flag)).toEqual([false, false, false])
    const names = graphOverlayCheck(set, 'names')
    expect([[], ['a', 'b']].map(names)).toEqual([true, true])
    const holed: string[] = []
    holed[1] = 'a'
    expect([['a', 1], 'a', { 0: 'a' }, holed].map(names)).toEqual([false, false, false, false])
    const raw = graphOverlayCheck(set, 'raw')
    expect([null, 1, 'a', [{ b: [false] }]].map(raw)).toEqual([true, true, true, true])
    expect([undefined, Number.NaN, new Map()].map(raw)).toEqual([false, false, false])
  })

  it('refuses a list with no item type', () => {
    expect(() =>
      compileOverlaySet(
        {
          overlays: [
            {
              name: 'names',
              subject: 'package',
              repeatable: false,
              merge: 'agree',
              written: true,
              value: { type: 'list' },
            },
          ],
        },
        ['package'],
      ),
    ).toThrow(GraphSpecError)
  })
})
