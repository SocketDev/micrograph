import { describe, expect, it } from 'vitest'

import { CORPUS_SPECS, corpusFiles, corpusHostOverlays, corpusLines, field, readCorpus, text, texts } from '../testing/test-corpus.js'
import { corpusParams, corpusQuery, corpusRunOptions, wrapperAnswer } from '../testing/test-corpus-query.js'

function specOf(name: string) {
  const spec = Object.hasOwn(CORPUS_SPECS, name) ? CORPUS_SPECS[name] : undefined
  if (!spec) {
    throw new Error(`The corpus has no spec ${name}`)
  }
  return spec()
}

describe('the corpus specs', () => {
  it.each(Object.keys(CORPUS_SPECS))('are the authored form of %s', name => {
    expect(JSON.parse(readCorpus(`specs/${name}.json`))).toEqual(JSON.parse(specOf(name).source))
  })
})

function memoized<T>(read: (name: string) => T): (name: string) => T {
  const found = new Map<string, T>()
  return name => {
    const known = found.get(name)
    if (known !== undefined) {
      return known
    }
    const value = read(name)
    found.set(name, value)
    return value
  }
}

const documentBytes = memoized(name => new TextEncoder().encode(readCorpus(`documents/${name}.json`)))
const hostOverlays = memoized(name => corpusHostOverlays(JSON.parse(readCorpus(`hosts/${name}.json`))))

describe.each(corpusFiles('queries', '.jsonl'))('the query corpus %s', file => {
  const cases = corpusLines(`queries/${file}`)
  it.each(cases.map(each => [text(each, 'name'), each] as const))('%s', async (_, each) => {
    const host = field(each, 'host')
    const overlays = field(host, 'overlays')
    const marks = field(host, 'unresolvedOverlays')
    const answer = await wrapperAnswer(
      specOf(text(each, 'spec')),
      documentBytes(text(each, 'document')),
      overlays === undefined ? undefined : hostOverlays(text(host, 'overlays')),
      marks === undefined ? [] : texts(marks),
      corpusQuery(field(each, 'query')),
      corpusParams(field(each, 'params')),
      corpusRunOptions(field(each, 'options')),
    )
    const expected = field(each, 'expected')
    const checked =
      typeof answer === 'object' && answer !== null && 'problems' in answer && field(expected, 'problems') === undefined
        ? { ...answer, problems: undefined }
        : answer
    expect(JSON.parse(JSON.stringify(checked))).toEqual(expected)
  })
})
