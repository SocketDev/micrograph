import { describe, expect, it } from 'vitest'

import { MicroSBOMBuilder } from '@socketsecurity/micrograph/fact-builder'
import { composeMicroSBOM, exportMicroSBOM, importMicroSBOM, lockfileFormBreaks } from '@socketsecurity/micrograph/fact-document'
import { factEngine } from '@socketsecurity/micrograph/fact-engine'
import { MICRO_SBOM_DECLARATIONS, microSBOMBuilder, microSBOMQueries } from '@socketsecurity/micrograph/micro-sbom-facts'

import { DECLARATIONS, builder, queries } from '../helpers/example-facts.generated.js'

import type { GraphTypeDeclaration } from '@socketsecurity/micrograph/overlay-type-declarations'
import type { MicroSBOMDocument } from '@socketsecurity/micrograph/fact-document'

// A document stating `name` of one value of `type`, a named type `t`.
async function stating(name: string, type: GraphTypeDeclaration, value: unknown): Promise<MicroSBOMDocument> {
  const declarations = { t: { value: type }, [name]: { context: ['word'], value: { type: 'ref', name: 't', value: type } } } as const
  const b = new MicroSBOMBuilder(MICRO_SBOM_DECLARATIONS, declarations, (state) => state)
  b.state(name, b.producer({ tool: name }).package('alpha@1.0.0'), [value])
  return b.finish()
}

async function single(): Promise<MicroSBOMDocument> {
  const b = microSBOMBuilder()
  const workspace = b.producer({ tool: 'example' }).workspace()
  workspace.member('app').group('main').direct(workspace.dependency('alpha@1.0.0'))
  await workspace.commit()
  return b.finish()
}

// `single`'s text, with its dependency also stated unreached though its group reads it.
const UNREACHED_READ =
  '{"spec":"micro-sbom","version":1,"w":["alpha@1.0.0","app","example","main"],"f":{"i":"00","n":"03","p":"00"},"g":[{"t":"2","m":"01","g":"010","e":"00"}]}'

describe('fact documents', () => {
  it('read the words answers name', async () => {
    const document = await single()
    const engine = await factEngine(document)
    const answer = await engine.run(microSBOMQueries().match(($) => $.member()))
    engine.close()
    expect(answer.status).toBe('ok')
    const [[, , key] = []] = answer.status === 'ok' ? answer.items : []
    expect(key === undefined ? undefined : document.word(key)).toBe('app')
    expect(document.wordOf('app')).toBe(key)
    expect(document.words).toBe(4)
    expect(document.wordOf('beta@1.0.0')).toBeUndefined()
    expect(document.wordOf('\ud800')).toBeUndefined()
    for (const index of [-1, 0.5, 4, Number.NaN]) {
      expect(() => document.word(index)).toThrow(RangeError)
    }
  })

  it('give the declarations they were built with, and query by them', async () => {
    const b = builder()
    const producer = b.producer({ tool: 'example' })
    const workspace = producer.workspace()
    workspace.member('app')
    await workspace.commit()
    b.state.example.registry(producer.package('alpha@1.0.0'), 'https://registry.example')
    b.state.example.advisory(producer.package('alpha@1.0.0'), { id: 'EX-1' })
    const document = await b.finish()
    expect(Object.fromEntries(document.declarations())).toEqual(DECLARATIONS)
    expect(document.declarations()).toHaveLength(Object.keys(DECLARATIONS).length)
    const read = await importMicroSBOM(await exportMicroSBOM(document))
    expect(read.declarations()).toEqual([
      ['example.registry', { context: ['word'], value: { type: 'string' } }],
      ['example.advisory', DECLARATIONS['example.advisory']],
      ['advisory', { value: DECLARATIONS.advisory.value }],
    ])
    const registries = queries().match(($) => {
      const [, registry] = $.example.registry()
      return [registry]
    })
    for (const each of [document, read]) {
      const engine = await factEngine(each)
      expect(await engine.run(registries)).toMatchObject({ status: 'ok', items: [['https://registry.example']] })
      engine.close()
    }
    const spec = await factEngine(document, { predicates: {} })
    await expect(spec.run(registries)).rejects.toThrow(/example\.registry/)
    spec.close()
  })

  it('declare nothing a host did not', async () => {
    expect((await single()).declarations()).toEqual([])
  })

  it('give no declarations naming two types by one name, yet query them', async () => {
    const both = await composeMicroSBOM([await stating('example.text', { type: 'string' }, 'a'), await stating('example.number', { type: 'natural' }, 1)])
    expect(() => both.declarations()).toThrow(/^The document declares two types named t$/)
    const engine = await factEngine(both)
    const tools = await engine.run(microSBOMQueries().match(($) => [$.tool()[0]]))
    expect(tools.status === 'ok' ? tools.items.map(([tool]) => both.word(tool)).sort() : tools).toEqual(['example.number', 'example.text'])
    engine.close()
  })

  it('refuse a default engine over two predicates of one name', async () => {
    const both = await composeMicroSBOM([await stating('example.value', { type: 'string' }, 'a'), await stating('example.value', { type: 'natural' }, 1)])
    await expect(factEngine(both)).rejects.toThrow(/^The document declares example\.value beside another predicate of that name/)
    ;(await factEngine(both, { predicates: {} })).close()
  })

  it('report workspaces not in lockfile form, within budget', async () => {
    expect(await lockfileFormBreaks(await single())).toEqual([])
    const broken = await importMicroSBOM(UNREACHED_READ)
    expect(await lockfileFormBreaks(broken, { budget: Number.POSITIVE_INFINITY })).toEqual([
      { graph: 0, workspace: 0, detail: 'it lists dependency 0 as unreached, which a group reads alike' },
    ])
    await expect(lockfileFormBreaks(broken, { budget: 1 })).rejects.toThrow(/^check needs more than 1 steps$/)
    await expect(lockfileFormBreaks(broken, { budget: Number.NaN })).rejects.toThrow(/^The budget is no number$/)
  })
})
