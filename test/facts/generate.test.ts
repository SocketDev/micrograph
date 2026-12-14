import { fileURLToPath } from 'node:url'

import { describe, expect, it } from 'vitest'

import { checkFactsSBOMModule, generateFactsSBOMModule } from '../../src/facts/generate.js'

const path = (file: string): string => fileURLToPath(new URL(`../../${file}`, import.meta.url))

const SCOPE = { context: ['workspace', 'word', 'group', 'dependency'], value: { type: 'string' } }

describe('generated fact modules', () => {
  it('name a stale module', () => {
    const declarations = { 'example.other': SCOPE }
    expect(() => checkFactsSBOMModule(declarations, path('test/helpers/example-facts.generated.ts'), { source: 'other.json' })).toThrow(
      /example-facts\.generated\.ts is not the module other\.json generates/,
    )
  })

  it('refuse names the spec or the API holds, and names both a predicate and a namespace', () => {
    const refused = (declarations: unknown) => () => generateFactsSBOMModule(declarations, { source: 'refused.json' })
    expect(refused({ group: SCOPE })).toThrow('group takes the name group')
    expect(refused({ 'cyclonedx.extra': SCOPE })).toThrow('takes the name cyclonedx')
    expect(refused({ 'walk.extra': SCOPE })).toThrow('takes the name walk')
    expect(refused({ rows: SCOPE })).toThrow('takes the name rows')
    expect(refused({ stated: SCOPE })).toThrow('takes the name stated')
    expect(refused({ constructor: SCOPE })).toThrow('takes the name constructor')
    expect(refused({ example: SCOPE, 'example.scope': SCOPE })).toThrow('example is also a namespace')
    expect(refused({ 'example.': SCOPE })).toThrow('empty name segment')
    expect(refused({ 'example.a*/b': SCOPE })).toThrow('holds a line break or */')
    expect(refused({ 'example.a\nb': SCOPE })).toThrow('holds a line break or */')
    expect(() => generateFactsSBOMModule({}, { source: 'a*/b.json' })).toThrow('holds a line break or */')
  })

  it('refuse what the writer would', () => {
    const refused = (entry: unknown) => () => generateFactsSBOMModule({ 'example.x': entry }, { source: 'refused.json' })
    expect(refused({ context: ['package'] })).toThrow('is no sort')
    expect(refused({ context: [['dependency', 'dependency']] })).toThrow('names a sort twice')
    expect(refused({ context: [['dependency']] })).toThrow('a union of fewer than two sorts')
    expect(refused({ context: [['dependency', 'package']] })).toThrow('is no sort')
    expect(refused({ context: ['word'], value: { type: 'string' }, values: [] })).toThrow('both value and values')
    expect(refused({ context: ['word'], value: { type: 'text' } })).toThrow('no value type text')
    expect(refused({ context: ['word'], value: { type: 'string', max: 3 } })).toThrow('no member max')
    expect(refused({ context: ['word'], value: { type: 'enum', values: [1] } })).toThrow('is no string')
    expect(refused({ context: ['word'], value: { type: 'ref', name: 'nowhere' } })).toThrow('names no type nowhere')
    expect(refused({ context: ['word'], value: { ref: 'nowhere' } })).toThrow('type is no string')
    expect(refused({ context: ['word'], written: 'no' })).toThrow('true or false')
    expect(refused({ context: ['word'], scope: 'use' })).toThrow('no member scope')
    expect(() =>
      generateFactsSBOMModule(
        { loop: { value: { type: 'list', items: { type: 'ref', name: 'loop' } } }, 'example.x': { context: [], value: { type: 'ref', name: 'loop' } } },
        { source: 'refused.json' },
      ),
    ).toThrow('Type loop holds itself')
    expect(() =>
      generateFactsSBOMModule(
        { level: { value: { type: 'string' } }, 'example.x': { context: [], value: { type: 'ref', name: 'level', value: { type: 'boolean' } } } },
        { source: 'refused.json' },
      ),
    ).toThrow('types level unlike its declaration')
  })

  it('refuse what the writer refuses, as the builder would declare it', () => {
    const refused = (declarations: unknown) => () => generateFactsSBOMModule(declarations, { source: 'refused.json' })
    expect(refused({ 'example.x': { context: [] } })).toThrow('has no columns')
    expect(refused({ 'example/x': { context: ['word'] } })).toThrow(/\//)
    expect(refused({ 'example.x': { context: ['word'], value: { type: 'union', alternatives: { one: { type: 'string' } } } } })).toThrow(/alternatives/)
    expect(refused({ location: { value: { type: 'string' } }, 'example.x': { context: ['word'], value: { type: 'ref', name: 'location' } } })).toThrow(/location/)
    expect(refused({ definedAt: { value: { type: 'string' } } })).toThrow('definedAt is declared by FactsSBOM')
    expect(refused({ 'example.x': { values: [{ type: 'string' }] } })).toThrow('example.x has neither context nor value')
  })

  it('make a `__proto__` segment, type or member a member', () => {
    expect(generateFactsSBOMModule({ 'example.__proto__.x': SCOPE }, { source: 'proto.json' })).toContain("['__proto__']: {")
    const proto = { type: 'object', properties: { ['__proto__']: { type: 'string' }, other: { type: 'string' } } }
    const module = generateFactsSBOMModule(JSON.parse(JSON.stringify({ 'example.p': { context: ['word'], value: proto } })), { source: 'proto.json' })
    expect(module).toContain('"properties":{["__proto__"]:{"type":"string"},"other":{"type":"string"}}')
  })

  it('carry each named type into the refs that name it', () => {
    const module = generateFactsSBOMModule(
      { level: { value: { type: 'enum', values: ['high'] } }, 'example.level': { context: ['word'], value: { type: 'ref', name: 'level' } } },
      { source: 'levels.json' },
    )
    expect(module).toContain('"example.level": {"context":["word"],"value":{"type":"ref","name":"level","value":{"type":"enum","values":["high"]}}}')
  })
})
