import { readFileSync } from 'node:fs'

import { describe, expect, it } from 'vitest'

import { MicroSBOMBuilder } from '@socketsecurity/micrograph/fact-builder'
import { composeMicroSBOM, exportMicroSBOM, importMicroSBOM } from '@socketsecurity/micrograph/fact-document'
import { MICRO_SBOM_DECLARATIONS, microSBOMBuilder } from '@socketsecurity/micrograph/micro-sbom-facts'

import { DECLARATIONS, Statements, builder } from '../helpers/example-facts.generated.js'

import type { MicroSBOMProducer, MicroSBOMSubject } from '@socketsecurity/micrograph/fact-builder'

type Builder = MicroSBOMBuilder<Statements>

function project(b: Builder, producer: MicroSBOMProducer, prefix: string): Promise<void> {
  const workspace = producer.workspace()
  const app = workspace.member('.').root()
  const lib = workspace.member('lib').memberPackage(`${prefix}lib@0.1.0`)
  const alpha = workspace.dependency(`${prefix}alpha@1.0.0`)
  const beta = workspace.dependency(`${prefix}beta@2.0.0`)
  app.group('main').direct(lib, alpha)
  lib.group('main').direct(beta)
  alpha.dependsOn(beta)
  b.state.definedAt(app, { file: 'pom.xml' })
  b.state.example.scope(app.group('main'), 'runtime')
  b.state.example.registry(producer.package(`${prefix}alpha@1.0.0`), 'https://registry.example')
  return workspace.commit()
}

function defined(text: string): object {
  const document: unknown = JSON.parse(text)
  if (typeof document !== 'object' || document === null || !('f' in document) || typeof document.f !== 'object' || document.f === null) {
    throw new Error('No define facts')
  }
  return document.f
}

async function written(b: MicroSBOMBuilder<unknown>): Promise<string> {
  return exportMicroSBOM(await b.finish())
}

describe('the fact builder', () => {
  it('states what the README shows', async () => {
    const b = microSBOMBuilder()
    const producer = b.producer({ tool: 'example' })
    const workspace = producer.workspace()
    const app = workspace.member('.').root()
    const express = workspace.dependency('express@4.21.2')
    const debug = workspace.dependency('debug@2.6.9')
    app.group('main').direct(express)
    express.dependsOn(debug)
    b.state.definedAt(app, { file: 'package.json' })
    await workspace.commit()
    const readme = readFileSync(new URL('../../README.md', import.meta.url), 'utf8')
    const shown = /writes:\n\n```json\n(.*?)\n```/s.exec(readme)?.[1]
    const written: unknown = JSON.parse(await exportMicroSBOM(await b.finish()))
    expect(JSON.stringify(written, null, 2)).toBe(shown)
  })

  it('writes the same text whatever order the input comes in', async () => {
    const first = builder()
    await project(first, first.producer({ tool: 'maven' }), '')
    const second = builder()
    const producer = second.producer({ tool: 'maven' })
    const workspace = producer.workspace()
    const beta = workspace.dependency('beta@2.0.0')
    const alpha = workspace.dependency('alpha@1.0.0').dependsOn(beta)
    const lib = workspace.member('lib')
    const app = workspace.member('.')
    second.state.example.registry(producer.package('alpha@1.0.0'), 'https://registry.example')
    second.state.example.scope(app.group('main'), 'runtime')
    lib.group('main').direct(beta)
    app.group('main').direct(alpha, lib)
    second.state.definedAt(app, { file: 'pom.xml' })
    lib.memberPackage('lib@0.1.0')
    app.root()
    await workspace.commit()
    expect(await written(second)).toBe(await written(first))
  })

  it('takes workspaces of several producers committing at once', async () => {
    const together = builder()
    const producers = Array.from({ length: 8 }, (_, at) => together.producer({ tool: `tool-${at}` }))
    await Promise.all(producers.map((producer, at) => project(together, producer, `p${at}-`)))
    const inTurn = builder()
    for (let at = 0; at < 8; at++) {
      await project(inTurn, inTurn.producer({ tool: `tool-${at}` }), `p${at}-`)
    }
    expect(await written(together)).toBe(await written(inTurn))
  })

  it('reads back and composes what it writes', async () => {
    const b = builder()
    await project(b, b.producer({ tool: 'maven' }), '')
    const text = await written(b)
    const read = await importMicroSBOM(text)
    expect(await exportMicroSBOM(read)).toBe(text)
    expect(await exportMicroSBOM(await composeMicroSBOM([read, await importMicroSBOM(new TextEncoder().encode(text))]))).toBe(text)
    const other = builder()
    await project(other, other.producer({ tool: 'gradle' }), '')
    expect((await composeMicroSBOM([read, await other.finish()])).graphs).toBe(2)
  })

  it('streams its text in pieces of the size asked, and stops when left', async () => {
    const b = builder()
    await project(b, b.producer({ tool: 'maven' }), '')
    const document = await b.finish()
    const text = await exportMicroSBOM(document)
    const pieces: Uint8Array[] = []
    for await (const piece of document.pieces(7)) {
      pieces.push(piece)
    }
    expect(pieces.every((piece) => piece.length <= 7)).toBe(true)
    expect(Buffer.concat(pieces).toString()).toBe(text)
    for await (const piece of document.pieces(1)) {
      expect(piece.length).toBe(1)
      break
    }
    expect(() => document.native.text(0)).toThrow('A piece holds 1 to')
  })

  it('refuses words and values that are no I-JSON', async () => {
    const b = builder()
    expect(() => b.producer({ tool: 'lone \ud800' })).toThrow('lone surrogate')
    const producer = b.producer({ tool: 'example' })
    b.state.example.registry(producer.package('alpha@1.0.0'), 'no \ufdd0')
    await expect(b.finish()).rejects.toThrow('noncharacter U+FDD0')
  })

  it('resolves members apart as entries of their own', async () => {
    const b = microSBOMBuilder()
    const workspace = b.producer({ tool: 'example-tool' }).workspace()
    const app = workspace.member('app').root()
    const lib = workspace.member('lib')
    const gamma1 = workspace.dependency('gamma@1.0.0')
    const beta1 = workspace.dependency('beta@2.0.0').dependsOn(gamma1)
    app.group('main').direct(workspace.dependency('alpha@1.0.0').dependsOn(beta1))
    const gamma2 = workspace.dependency('gamma@2.0.0')
    const beta2 = workspace.dependency('beta@2.0.0').dependsOn(gamma2)
    lib.group('main').direct(workspace.dependency('alpha@1.0.0').dependsOn(beta2))
    await workspace.commit()
    expect(defined(await written(b))).toHaveProperty('r')
  })

  it('states modules, cycles and flags', async () => {
    const b = microSBOMBuilder()
    const workspace = b.producer({ tool: 'example-tool' }).workspace()
    const app = workspace.member('app').root()
    const lib = workspace.member('lib')
    const alpha = workspace.dependency('alpha@1.0.0').unresolved()
    const beta = workspace.dependency('beta@2.0.0').incomplete().dependsOn(alpha)
    alpha.dependsOn(beta)
    const module = workspace.module(lib).dependsOn(beta).incomplete()
    app.group('main').direct(module).unresolved()
    app.group('test').direct(lib).incomplete()
    lib.group('main').direct(alpha)
    await expect(workspace.commit()).resolves.toBeUndefined()
    expect(await written(b)).toContain('"lib"')
  })

  it('names each statement reaching nothing at commit, stating the rest', async () => {
    const b = builder()
    const workspace = b.producer({ tool: 'example-tool' }).workspace()
    const app = workspace.member('app')
    const alpha = workspace.dependency('alpha@1.0.0')
    const stray = workspace.dependency('stray@1.0.0')
    app.group('main').direct(alpha)
    b.state.example.scope(app.group('main').dependency(stray), 'test')
    b.state.example.scope(app.group('main').dependency(alpha), 'test')
    b.state.definedAt(app, { file: 'package.json' })
    await expect(workspace.commit()).rejects.toThrow('Group main of member app reaches no entry 1 (stray@1.0.0)')
    const text = await written(b)
    expect(text).toContain('"test"')
    expect(text).toContain('"package.json"')
  })

  it('refuses a value its predicate does not declare', async () => {
    const b = builder()
    const workspace = b.producer({ tool: 'example-tool' }).workspace()
    const app = workspace.member('app')
    app.group('main').direct(workspace.dependency('alpha@1.0.0'))
    b.state.definedAt(app, { file: 'package.json', start: -1 })
    await expect(workspace.commit()).rejects.toThrow()
    await expect(b.finish()).rejects.toThrow()
  })

  it('refuses a statement with too few, too many or unwritable values', async () => {
    const b = new MicroSBOMBuilder(MICRO_SBOM_DECLARATIONS, DECLARATIONS, (state) => state)
    const producer = b.producer({ tool: 'example-tool' })
    const alpha = producer.package('alpha@1.0.0')
    expect(() => b.state('example.registry', alpha, [Symbol('a')])).toThrow('is no JSON value')
    expect(() => b.state('example.registry', alpha, [1n])).toThrow()
    b.state('example.registry', alpha, ['https://registry.example'])
    b.state('example.registry', alpha, [])
    b.state('example.registry', alpha, ['a', 'b'])
    await expect(b.finish()).rejects.toThrow('example.registry takes 1 values, not 0')
  })

  it('states values of any text and length', async () => {
    const b = builder()
    const producer = b.producer({ tool: 'example-tool' })
    const workspace = producer.workspace()
    const files = ['é/😀/package.json', `${'deep/'.repeat(400)}package.json`, '"quoted"\\path']
    for (const [at, file] of files.entries()) {
      const member = workspace.member(`m${at}`)
      member.group('main').direct(workspace.dependency(`p${at}@1.0.0`))
      b.state.definedAt(member, { file })
      b.state.example.registry(producer.package(`p${at}@1.0.0`), file)
    }
    await workspace.commit()
    const text = await exportMicroSBOM(await b.finish())
    for (const file of files) {
      expect(text).toContain(JSON.stringify(file))
    }
  })

  it('holds what is not written and leaves it out of the text', async () => {
    const build = async (stated: boolean) => {
      const b = builder()
      const producer = b.producer({ tool: 'example-tool' })
      const workspace = producer.workspace()
      workspace.member('app').group('main').direct(workspace.dependency('alpha@1.0.0'))
      await workspace.commit()
      if (stated) {
        b.state.example.hidden(producer.package('alpha@1.0.0'), 'kept')
      }
      return b.finish()
    }
    const plain = await exportMicroSBOM(await build(false))
    expect(await exportMicroSBOM(await build(true))).toBe(plain)
    expect(await exportMicroSBOM(await composeMicroSBOM([await build(true), await build(false)]))).toBe(plain)
  })

  it('states terms of any declared signature, a value for each value column', async () => {
    const b = new MicroSBOMBuilder(MICRO_SBOM_DECLARATIONS, { ...DECLARATIONS, 'example.either': { context: [['word', 'group']] } }, (state) => ({
      typed: new Statements(state),
      either: (subject: MicroSBOMSubject) => state('example.either', subject, []),
    }))
    const producer = b.producer({ tool: 'example-tool' })
    const workspace = producer.workspace()
    const app = workspace.member('app')
    const alpha = workspace.dependency('alpha@1.0.0')
    const beta = workspace.dependency('beta@2.0.0')
    alpha.dependsOn(beta)
    const main = app.group('main').direct(alpha)
    b.state.typed.example.pair(producer.terms('alpha@1.0.0', 'beta@2.0.0'), 'pinned-by', 3)
    b.state.typed.example.node(producer.terms(workspace, main))
    b.state.typed.example.node(producer.terms(workspace, app.dependency(beta)))
    b.state.typed.example.uses(producer.terms(main.dependency(alpha), app.dependency(beta)))
    b.state.either(producer.terms('alpha@1.0.0'))
    b.state.either(producer.terms(main))
    await workspace.commit()
    const document: unknown = JSON.parse(await written(b))
    const graphs = typeof document === 'object' && document !== null && 'g' in document && Array.isArray(document.g) ? document.g : []
    const [graph]: unknown[] = graphs
    expect(Object.keys(typeof graph === 'object' && graph !== null ? graph : {})).toEqual(
      expect.arrayContaining(['example.pair', 'example.node', 'example.uses', 'example.either']),
    )
    expect(JSON.stringify(document)).toContain('pinned-by')
  })

  it('refuses terms of two workspaces or another producer, and names a dependency its member does not reach', async () => {
    const b = builder()
    const producer = b.producer({ tool: 'example-tool' })
    const [one, two] = [producer.workspace(), producer.workspace()]
    const [app, cli] = [one.member('app'), two.member('cli')]
    const alpha = one.dependency('alpha@1.0.0')
    const stray = one.dependency('stray@1.0.0')
    expect(() => producer.terms(app.dependency(alpha), cli.dependency(two.dependency('alpha@1.0.0')))).toThrow('Terms are of one workspace')
    expect(() => b.producer({ tool: 'other' }).terms(app.dependency(alpha))).toThrow("another producer's")
    app.group('main').direct(alpha)
    b.state.example.uses(producer.terms(app.dependency(alpha), app.dependency(stray)))
    b.state.example.uses(producer.terms(app.dependency(alpha), app.dependency(alpha)))
    await expect(one.commit()).rejects.toThrow('Member app reaches no entry 1 (stray@1.0.0)')
    await two.commit()
    expect(await written(b)).toContain('example.uses')
  })

  it('states who made a graph no resolver ran for', async () => {
    const b = builder()
    const host = b.producer({ generatedBy: { name: 'example-advisories', version: '1.0.0' } })
    b.state.example.registry(host.package('alpha@1.0.0'), 'https://registry.example')
    const text = await written(b)
    expect(text).toContain('"example-advisories"')
    expect(text).not.toContain('"t":')
  })

  it('refuses handles of another workspace or builder', () => {
    const b = builder()
    const producer = b.producer({ tool: 'example-tool' })
    const [one, two] = [producer.workspace(), producer.workspace()]
    const [app, cli] = [one.member('app'), two.member('cli')]
    const [alpha, beta] = [one.dependency('alpha@1.0.0'), two.dependency('beta@2.0.0')]
    expect(() => alpha.dependsOn(beta)).toThrow("The entry is another workspace's")
    expect(() => app.group('main').direct(cli)).toThrow("The member is another workspace's")
    expect(() => one.module(cli)).toThrow("The member is another workspace's")
    expect(() => app.dependency(beta)).toThrow("The entry is another workspace's")
    expect(() => cli.group('main').dependency(alpha)).toThrow("The entry is another workspace's")
    const other = builder()
    expect(() => other.state.example.registry(producer.package('alpha@1.0.0'), 'https://registry.example')).toThrow(
      "The subject is another builder's",
    )
    expect(() => other.state.example.scope(app.group('main'), 'test')).toThrow("The subject is another builder's")
  })

  it('takes inline declarations, refusing one named like its own', async () => {
    expect(() => new MicroSBOMBuilder(MICRO_SBOM_DECLARATIONS, { definedAt: { context: ['word'] } }, (state) => state)).toThrow(
      'definedAt is declared by MicroSBOM',
    )
    const b = new MicroSBOMBuilder(MICRO_SBOM_DECLARATIONS, { 'example.inline': { context: ['word'], value: { type: 'string' } } }, (state) => state)
    const producer = b.producer({ tool: 'example-tool' })
    b.state('example.inline', producer.package('alpha@1.0.0'), ['stated'])
    expect(await written(b)).toContain('"stated"')
  })

  it('opens no producer or workspace once finishing', async () => {
    const b = microSBOMBuilder()
    const producer = b.producer({ tool: 'example-tool' })
    const finished = b.finish()
    expect(() => b.producer({ tool: 'late' })).toThrow('The builder is finishing')
    expect(() => producer.workspace()).toThrow('The builder is finishing')
    expect((await finished).graphs).toBe(1)
  })

  it('declares none of its own predicates in the text', async () => {
    const b = microSBOMBuilder()
    const producer = b.producer({ tool: 'example-tool', generatedBy: { name: 'example-tool', version: '1.0.0' } })
    const workspace = producer.workspace()
    const app = workspace.member('app')
    const alpha = workspace.dependency('alpha@1.0.0')
    app.group('main').direct(alpha)
    b.state.environment(workspace, { os: 'linux' })
    b.state.definedAt(app, { file: 'package.json' })
    b.state.declaredAt(app.dependency(alpha), { file: 'package.json', start: 3 })
    b.state.writtenAt(app.dependency(alpha), { file: 'package-lock.json' })
    await workspace.commit()
    const document: unknown = JSON.parse(await written(b))
    expect(typeof document === 'object' && document !== null && !('e' in document)).toBe(true)
  })

  it('finishes only once every workspace is committed', async () => {
    const b = microSBOMBuilder()
    b.producer({ tool: 'example-tool' }).workspace().member('app')
    await expect(b.finish()).rejects.toThrow('1 workspaces are not committed')
  })
})
