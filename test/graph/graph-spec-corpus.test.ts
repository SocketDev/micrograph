import { describe, expect, it } from 'vitest'

import { MICRO_SBOM_SPEC } from '../../src/format/document.js'
import { GraphQueryEngine } from '../../src/query/graph-query.js'
import { NATIVE } from '../helpers/test-query.js'
import { below, random } from '../helpers/test-scenarios.js'
import {
  type SpecOutcome,
  child,
  editedSpec,
  isRecord,
  specBase,
  specCorpus,
  specCorpusText,
  specOutcome,
} from '../helpers/test-spec-corpus.js'
import { GraphSpecError } from '../../src/graph/graph-spec.js'
import { GRAPH_MAX_DEPTH } from '../../src/util/i-json.js'

const CASES = specCorpus()

const TEXTS: readonly (readonly [string, string | undefined])[] = [
  ['a\ud800', 'Spec text: has a lone surrogate'],
  ['\udc00b', 'Spec text: has a lone surrogate'],
  ['\ud83d\ude00', undefined],
  ['\ufdd0', 'Spec text: has noncharacter U+FDD0'],
  ['a\uffff', 'Spec text: has noncharacter U+FFFF'],
  ['\u{10fffe}', 'Spec text: has noncharacter U+10FFFE'],
  ['\ufffd', undefined],
]

function nativeOutcome(json: unknown): SpecOutcome {
  try {
    return { compiled: JSON.parse(new NATIVE.NativeSpec(JSON.stringify(json)).compiled()) }
  } catch (error) {
    const thrown = error instanceof Error ? error.message : ''
    if (thrown.startsWith('spec:\n')) {
      return { refused: thrown.slice('spec:\n'.length) }
    }
    throw error
  }
}

describe('the spec corpus', () => {
  it('is what compileGraphSpec makes of each case', async () => {
    await expect(specCorpusText(CASES)).toMatchFileSnapshot('../../corpus/format/spec.jsonl')
  })

  it.each(CASES.map(entry => [entry.name, entry] as const))('compiles natively alike: %s', (_, entry) => {
    expect(nativeOutcome(editedSpec(specBase(entry.base), entry.edits))).toEqual(entry.expected)
  })
})

type Path = readonly (string | number)[]

function places(value: unknown, path: Path = []): Path[] {
  const members: [string | number, unknown][] = Array.isArray(value)
    ? [...value.entries()]
    : isRecord(value)
      ? Object.entries(value)
      : []
  return [path, ...members.flatMap(([key, member]) => places(member, [...path, key]))]
}

function valueAt(value: unknown, path: Path): unknown {
  return path.reduce(child, value)
}

function texts(value: unknown): string[] {
  return places(value).flatMap(path => {
    const at = valueAt(value, path)
    const key = path.at(-1)
    return [...(typeof at === 'string' ? [at] : []), ...(typeof key === 'string' ? [key] : [])]
  })
}

describe('a spec compiled natively', () => {
  it('compiles mutated specs as compileGraphSpec does', () => {
    const next = random(0x2545f491)
    const pick = (bound: number) => below(next, bound)
    const bases = ['src/format/micro-sbom-spec.json', 'test/helpers/test-atlas-spec.json'].map(specBase)
    const pool: unknown[] = [null, true, false, 0, 1, 2, -1, 1.5, '', [], {}, [[]], ['reached'], 'cycle', '0', '10', ...TEXTS.map(([text]) => text)]
    for (const base of bases) {
      pool.push(...new Set(texts(base)))
    }
    const names = pool.filter(value => typeof value === 'string')
    let compiled = 0
    for (let round = 0; round < 4000; round++) {
      const json = structuredClone(bases[pick(bases.length)])
      const changes: string[] = []
      for (let change = 1 + pick(3); change > 0; change--) {
        const all = places(json).filter(path => path.length > 0)
        const path = all[pick(all.length)] ?? []
        const parent = valueAt(json, path.slice(0, -1))
        const key = path.at(-1) ?? ''
        const choice = pick(5)
        const value = choice === 0 ? structuredClone(valueAt(json, all[pick(all.length)] ?? [])) : pool[pick(pool.length)]
        if (choice === 4 && Array.isArray(parent)) {
          parent.push(value)
          changes.push(`${path.slice(0, -1).join('.')}.- = ${JSON.stringify(value)}`)
        } else if (choice === 4 && isRecord(parent)) {
          const name = names[pick(names.length)] ?? ''
          parent[name] = value
          changes.push(`${[...path.slice(0, -1), name].join('.')} = ${JSON.stringify(value)}`)
        } else if (choice === 1 && isRecord(parent)) {
          Reflect.deleteProperty(parent, String(key))
          changes.push(`delete ${path.join('.')}`)
        } else if (choice === 1 && Array.isArray(parent) && typeof key === 'number') {
          parent.splice(key, 1)
          changes.push(`remove ${path.join('.')}`)
        } else if (Array.isArray(parent) && typeof key === 'number') {
          parent[key] = value
          changes.push(`${path.join('.')} = ${JSON.stringify(value)}`)
        } else if (isRecord(parent)) {
          parent[String(key)] = value
          changes.push(`${path.join('.')} = ${JSON.stringify(value)}`)
        }
      }
      const expected = specOutcome(json)
      compiled += 'compiled' in expected ? 1 : 0
      expect({ changes, outcome: nativeOutcome(json) }).toEqual({ changes, outcome: expected })
    }
    expect(compiled).toBeGreaterThan(100)
  }, 60_000)

  it('throws a refusal as a GraphSpecError', () => {
    const spec = { ...MICRO_SBOM_SPEC, source: '{}' }
    expect(() => new GraphQueryEngine(spec, new Uint8Array())).toThrow(
      new GraphSpecError('Spec blocks: is no list'),
    )
  })

  it('refuses lone surrogates and noncharacters as compileGraphSpec does', () => {
    const base = specBase('test/helpers/test-atlas-spec.json')
    for (const [text, refused] of TEXTS) {
      for (const json of [
        editedSpec(base, [{ path: ['name'], value: text }]),
        editedSpec(base, [{ path: ['subjects', text], value: [{ block: 'place' }] }]),
      ]) {
        const expected = specOutcome(json)
        expect(expected).toEqual(refused === undefined ? { compiled: expect.anything() } : { refused })
        expect(nativeOutcome(json)).toEqual(expected)
      }
    }
  })

  it('refuses a spec nested past the limit as compileGraphSpec does', () => {
    const base = specBase('test/helpers/test-atlas-spec.json')
    // An unread root member holds the nesting below the root.
    const nested = (depth: number) => {
      let value: unknown = 1
      for (let level = 1; level < depth; level++) {
        value = [value]
      }
      return editedSpec(base, [{ path: ['unread'], value }])
    }
    for (const [depth, expected] of [
      [GRAPH_MAX_DEPTH, { compiled: expect.anything() }],
      [GRAPH_MAX_DEPTH + 1, { refused: `Spec text: nests deeper than ${GRAPH_MAX_DEPTH}` }],
    ] as const) {
      const json = nested(depth)
      expect(specOutcome(json)).toEqual(expected)
      expect(nativeOutcome(json)).toEqual(specOutcome(json))
    }
  })

  it('refuses text with duplicate names, numbers beyond binary64 or no JSON', () => {
    for (const text of ['{"name":"a","name":"b"}', '{"version":1e400}', '[']) {
      expect(() => new NATIVE.NativeSpec(text)).toThrow(/^spec:\nSpec text: /)
    }
  })
})
