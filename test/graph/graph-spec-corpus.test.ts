import { describe, expect, it } from 'vitest'

import { NATIVE } from '../helpers/test-query.js'
import { below, random } from '../helpers/test-scenarios.js'
import {
  child,
  editedSpec,
  engineDescription,
  isRecord,
  specBase,
  specCorpus,
  specCorpusText,
  specOutcome,
} from '../helpers/test-spec-corpus.js'
import { describeGraphSpec } from '../helpers/test-spec-description.js'
import { GraphSpecError, compileGraphSpec } from '../../src/graph/graph-spec.js'
import { GRAPH_MAX_DEPTH } from '../../src/util/i-json.js'

import type { GraphSpec } from '../../src/graph/graph-spec.js'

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

// The engine's description, kept to the members the decoded spec describes.
function heldPart(compiled: unknown, held: unknown): unknown {
  if (Array.isArray(compiled) && Array.isArray(held)) {
    return compiled.map((each, at) => heldPart(each, held[at]))
  }
  if (isRecord(compiled) && isRecord(held)) {
    return Object.fromEntries(Object.keys(held).map(key => [key, heldPart(compiled[key], held[key])]))
  }
  return compiled
}

function decoded(spec: GraphSpec): { readonly held: unknown; readonly expected: unknown } {
  const held = describeGraphSpec(spec)
  return { held, expected: heldPart(engineDescription(spec), held) }
}

describe('the spec corpus', () => {
  it('is what the engine makes of each case', async () => {
    await expect(specCorpusText(CASES)).toMatchFileSnapshot('../../corpus/format/spec.jsonl')
  })

  it.each(CASES.filter(entry => 'compiled' in entry.expected).map(entry => [entry.name, entry] as const))(
    'decodes as the engine describes it: %s',
    (_, entry) => {
      const { held, expected } = decoded(compileGraphSpec(editedSpec(specBase(entry.base), entry.edits)))
      expect(held).toEqual(expected)
    },
  )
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

describe('a compiled spec', () => {
  it('decodes mutated specs as the engine describes them', () => {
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
      let spec: GraphSpec
      try {
        spec = compileGraphSpec(json)
      } catch (error) {
        if (error instanceof GraphSpecError) {
          continue
        }
        throw new Error(`After ${changes.join('; ')}`, { cause: error })
      }
      compiled++
      const { held, expected } = decoded(spec)
      expect({ changes, held }).toEqual({ changes, held: expected })
    }
    expect(compiled).toBeGreaterThan(100)
  }, 60_000)

  it('decodes a reach path of any length', () => {
    const path = ['regions', 'routes', 'starts', ...Array.from({ length: 100_000 }, () => 'next')]
    const spec = compileGraphSpec(
      editedSpec(specBase('test/helpers/test-atlas-spec.json'), [
        { path: ['subjects', 'mapPlace'], value: [{ block: 'map' }, { reach: { roots: [path], step: 'next', collect: [['reached', 'at']], kind: 'place' } }] },
      ]),
    )
    const level = spec.subjects.get('mapPlace')?.levels[1]
    let below = level?.type === 'reach' ? level.roots : []
    let depth = 0
    while (below[0]) {
      depth++
      below = below[0].below
    }
    expect(depth).toBe(path.length)
  })

  it('refuses lone surrogates and noncharacters', () => {
    const base = specBase('test/helpers/test-atlas-spec.json')
    for (const [text, refused] of TEXTS) {
      for (const json of [
        editedSpec(base, [{ path: ['name'], value: text }]),
        editedSpec(base, [{ path: ['subjects', text], value: [{ block: 'place' }] }]),
      ]) {
        expect(specOutcome(json)).toEqual(refused === undefined ? { compiled: expect.anything() } : { refused })
      }
    }
  })

  it('refuses a spec nested past the limit', () => {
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
      expect(specOutcome(nested(depth))).toEqual(expected)
    }
  })

  it('refuses text with duplicate names, numbers beyond binary64 or no JSON', () => {
    for (const text of ['{"name":"a","name":"b"}', '{"version":1e400}', '[']) {
      expect(() => new NATIVE.NativeSpec(text)).toThrow(/^spec:\nSpec text: /)
    }
  })
})
