import { describe, expect, it } from 'vitest'

import { CORPUS_SPECS, corpusFiles, corpusHostOverlays, corpusSpec, corpusLines, field, readCorpus, text, texts } from '../helpers/test-corpus.js'
import { corpusParams, corpusQuery, corpusRunOptions, engineAnswer, wrapperAnswer } from '../helpers/test-corpus-query.js'
import { corpusStore, documentText, loadedCorpusStore } from '../helpers/test-corpus-store.js'
import { GraphQueryEngine, Q } from '../../src/query/graph-query.js'
import { listedResult } from '../helpers/test-query.js'
import { specSource } from '../helpers/test-spec-source.js'

describe('the corpus specs', () => {
  it.each(Object.keys(CORPUS_SPECS))('are the authored form of %s', name => {
    expect(JSON.parse(readCorpus(`specs/${name}.json`))).toEqual(JSON.parse(specSource(corpusSpec(name))))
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
      corpusSpec(text(each, 'spec')),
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

// A store loaded from the document, answering as over it, and one it was added to, answering as
// over the document it writes.
const stores = memoized(key => {
  const [spec, document] = key.split('\n')
  const load = async (add: boolean) => {
    const compiled = corpusSpec(spec ?? '')
    const bytes = documentBytes(document ?? '')
    if (!add) {
      return { store: await loadedCorpusStore(compiled, bytes), written: bytes }
    }
    const store = corpusStore(compiled)
    await store.addDocument(bytes)
    return { store, written: new TextEncoder().encode(await documentText(store)) }
  }
  return Promise.all([load(false), load(true)])
})

describe.each(corpusFiles('queries', '.jsonl'))('the query corpus %s from a store', file => {
  const cases = corpusLines(`queries/${file}`)
  it.each(cases.map(each => [text(each, 'name'), each] as const))('%s answers as the document it loaded or writes', async (_, each) => {
    const spec = corpusSpec(text(each, 'spec'))
    const host = field(each, 'host')
    const overlays = field(host, 'overlays')
    const marks = field(host, 'unresolvedOverlays')
    const answer = (build: Parameters<typeof engineAnswer>[0]) =>
      engineAnswer(
        build,
        overlays === undefined ? undefined : hostOverlays(text(host, 'overlays')),
        marks === undefined ? [] : texts(marks),
        corpusQuery(field(each, 'query')),
        corpusParams(field(each, 'params')),
        corpusRunOptions(field(each, 'options')),
      )
    for (const { store, written } of await stores(`${text(each, 'spec')}\n${text(each, 'document')}`)) {
      const fromStore = await answer(host => GraphQueryEngine.ofStore(store, host))
      const fromText = await answer(host => new GraphQueryEngine(spec, written, host))
      expect(fromStore).toEqual(fromText)
    }
  })
})

describe('a query engine of a store', () => {
  it('reads the nodes held when it was built, while the store goes on', async () => {
    const store = await loadedCorpusStore(corpusSpec('atlas'), documentBytes('atlas'))
    const stops = async (engine: GraphQueryEngine) => listedResult(await engine.run(engine.compile(Q.nodes('stop'))))
    const built = await GraphQueryEngine.ofStore(store)
    const before = await stops(built)
    await store.addDocument(documentBytes('atlas-rows'))
    expect(await stops(built)).toEqual(before)
    expect(await stops(await GraphQueryEngine.ofStore(store))).not.toEqual(before)
  })
})
