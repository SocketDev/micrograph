import { describe, expect, it } from 'vitest'

import { canonicalJson } from '../util/canonical-json.js'
import { RICH_SBOM_SPEC } from '../format/document.js'
import {
  graphOverlayRecordText,
  layOutGraphOverlay,
  layOutGraphOverlayTexts,
  readGraphOverlayForm,
} from './overlay-forms.js'

async function laidOut(values: readonly unknown[]) {
  const valueOf = new Map<string, unknown>()
  const texts = values.map(value => {
    if (value === undefined) {
      return undefined
    }
    const text = canonicalJson(value)
    valueOf.set(text, value)
    return text
  })
  const form = await layOutGraphOverlay(texts, valueOf)
  const textForm = await layOutGraphOverlayTexts(texts, valueOf.keys())
  if (form === undefined || textForm === undefined) {
    expect(textForm).toBe(form)
    return { form, read: [] }
  }
  const record = { type: 'overlay', name: 'dev', scope: [1, 2] }
  expect(
    graphOverlayRecordText(
      RICH_SBOM_SPEC,
      'dev',
      record.scope,
      values.length,
      textForm,
    ),
  ).toBe(canonicalJson({ ...record, subjects: values.length, ...form }))
  const valueAt = await readGraphOverlayForm(
    'dev',
    JSON.parse(JSON.stringify(form)),
    values.length,
  )
  return { form, read: values.map((_, position) => valueAt(position)) }
}

describe('Rich SBOM overlay forms', () => {
  it('writes no form when no subject has a value', async () => {
    expect((await laidOut([undefined, undefined])).form).toBeUndefined()
  })

  it('lists values inline when most stated values differ', async () => {
    const values = ['a', undefined, 'b', 'c']
    expect(await laidOut(values)).toEqual({
      form: { at: [0, 2, 1], entries: ['a', 'b', 'c'] },
      read: values,
    })
  })

  it('writes a symbol per subject where values change often', async () => {
    const values = Array.from({ length: 12 }, (_, at) =>
      at % 3 === 2 ? undefined : at % 2 === 0,
    )
    expect(await laidOut(values)).toEqual({
      form: { values: [false, true], column: '102012102012' },
      read: values,
    })
  })

  it('writes a symbol per run where values come in runs', async () => {
    const values = [
      ...Array<string>(40).fill('x'),
      ...Array<undefined>(30).fill(undefined),
      ...Array<string>(30).fill('y'),
    ]
    expect(await laidOut(values)).toEqual({
      form: { values: ['x', 'y'], column: '021', lengths: [40, 30, 30] },
      read: values,
    })
  })

  it('writes positions and a symbol per stated subject where few subjects have one', async () => {
    const values = Array.from({ length: 100 }, (_, at) =>
      at % 10 === 0 ? at % 20 === 0 : undefined,
    )
    expect(await laidOut(values)).toEqual({
      form: {
        values: [false, true],
        at: [0, 10, 10, 10, 10, 10, 10, 10, 10, 10],
        column: '1010101010',
      },
      read: values,
    })
  })

  it('writes symbols of a fixed width once there are 62 values or more', async () => {
    const values = Array.from({ length: 400 }, (_, at) => at % 100)
    const { form, read } = await laidOut(values)
    expect(read).toEqual(values)
    expect(form).toMatchObject({ values: values.slice(0, 100).toSorted() })
    expect(form && 'column' in form && form.column.length).toBe(800)
  })

  it('refuses a form that does not fit its subjects', async () => {
    const refuses = (overlay: Record<string, unknown>, subjects: number) =>
      expect(
        readGraphOverlayForm('dev', overlay, subjects),
      ).rejects.toThrow()
    await refuses({ values: [true], column: '01' }, 3)
    await refuses({ values: [true], column: '02' }, 2)
    await refuses({ values: [true], column: '01', lengths: [1, 1] }, 3)
    await refuses({ values: [true], column: '00', lengths: [1, 1] }, 2)
    await refuses({ at: [0, 0], entries: [true, true] }, 3)
    await refuses({ at: [3], entries: [true] }, 3)
    await refuses({ at: [0], values: [true], column: '1' }, 3)
    await refuses({ at: [0], entries: [true], column: '0' }, 3)
    await refuses({ at: [0], entries: [true], lengths: [1] }, 3)
  })
})
