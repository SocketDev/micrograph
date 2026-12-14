import { describe, expect, it } from 'vitest'

import { Q, V } from '../../src/query/graph-query.js'
import {
  FACTS_SBOM_OVERLAY_DECLARATIONS,
  defineGraphOverlayRegistry,
} from '../../src/overlay/overlay-registry.js'
import { FactsSBOMOverlays, composeFactsSBOMOverlays } from '../../src/overlay/overlay.js'
import { factsSBOMQueryEngine, factsSBOMStoreQueryEngine } from '../../src/query/facts-sbom-query.js'
import { SOCKET_OVERLAY_DECLARATIONS, SOCKET_UNRESOLVED_OVERLAYS } from '../../src/socket/socket-overlays.js'
import { FactsSBOMStore } from '../../src/store/store.js'
import { CORPUS_REGISTRIES, readCorpus } from '../helpers/test-corpus.js'
import { NATIVE, documentText, subjectPaths } from '../helpers/test-query.js'
import { answered, identity, factsSBOMOf } from '../helpers/test-utils.js'

import type { GraphQueryEngine, GraphQueryNode, QueryExpr, GraphQuerySort } from '../../src/query/graph-query.js'

const REGISTRY = defineGraphOverlayRegistry({ ...FACTS_SBOM_OVERLAY_DECLARATIONS, ...SOCKET_OVERLAY_DECLARATIONS })

// D's test group lists x; its main group reaches x through y. C lists y and
// x; B lists D as a module.
const DOC: unknown[] = [
  { type: 'package', id: 'x@1' },
  { type: 'package', id: 'y@1' },
  { type: 'dependency', package: 0 },
  { type: 'dependency', package: 1, dependsOn: [2] },
  { type: 'dependency', member: 11 },
  { type: 'dependencyGroup', name: 'main', direct: [3] },
  { type: 'dependencyGroup', name: 'test', direct: [2] },
  { type: 'dependencyGroup', name: 'main', direct: [4] },
  { type: 'dependencyGroup', name: 'main', direct: [3, 2] },
  { type: 'member', key: 'B', dependencyGroups: [7] },
  { type: 'member', key: 'C', dependencyGroups: [8] },
  { type: 'member', key: 'D', dependencyGroups: [5, 6] },
  { type: 'workspace', root: 9, members: [9, 10, 11] },
  { type: 'producer', tool: 't', workspaces: [12] },
]

async function engine(
  unresolvedOverlays: readonly string[] = SOCKET_UNRESOLVED_OVERLAYS,
  fromStore = false,
): Promise<GraphQueryEngine> {
  const overlays = await FactsSBOMOverlays.load(JSON.stringify(factsSBOMOf(DOC)), identity, REGISTRY)
  const numbering = await overlays.store.numbering()
  const node = (position: number) => numbering.nodeAt(position) ?? -1
  overlays.set('socket.unknown', [node(0)], true)
  overlays.set('maven.scope', [13, 12, 11, 6, 2].map(node), 'test')
  return fromStore
    ? factsSBOMStoreQueryEngine(overlays, { unresolvedOverlays })
    : factsSBOMQueryEngine(documentText(factsSBOMOf(DOC)), overlays, { unresolvedOverlays })
}

const USES = Q.subjects('group').under('use')

describe('FactsSBOM queries through the generic engine', () => {
  it('filters uses by a host overlay and names their packages', async () => {
    const found = await engine()
    const test = USES.where(Q.overlay('maven.scope').eq('test'))
    const uses = answered(await found.run(found.compile(test)))
    expect(await subjectPaths(uses.value)).toEqual([[13, 12, 11, 6, 2]])
    const packages = answered(
      await found.run(found.compile(test.ends().follow('subject'))),
    )
    expect(packages.value).toMatchObject({ nodes: [0] })
  })

  it('answers over the store of its overlays as over their document', async () => {
    const test = Q.why(Q.nodes('package').intersect(USES.where(Q.overlay('maven.scope').eq('test')).ends().follow('subject')), 2, { total: true })
    const [text, store] = await Promise.all([engine(), engine(SOCKET_UNRESOLVED_OVERLAYS, true)])
    expect(answered(await store.run(store.compile(test))).value).toEqual(answered(await text.run(text.compile(test))).value)
  })

  it('finds a use by each of its claims, held or read', async () => {
    const scoped = async (scope: 'test' | 'compile') => {
      const overlays = await FactsSBOMOverlays.load(JSON.stringify(factsSBOMOf(DOC)), identity, REGISTRY)
      const numbering = await overlays.store.numbering()
      overlays.set('maven.scope', [13, 12, 11, 6, 2].map(position => numbering.nodeAt(position) ?? -1), scope)
      return overlays
    }
    const composed = await composeFactsSBOMOverlays(REGISTRY, identity, [await scoped('test'), await scoped('compile')])
    const document = await composed.document()
    const read = await FactsSBOMOverlays.load(JSON.stringify(document), identity, REGISTRY)
    const scope = Q.overlay('maven.scope')
    const tests = [
      scope.eq('test'),
      scope.eq('compile'),
      scope.eq('runtime'),
      scope.match(V.in(['compile', 'runtime'])),
      scope.match(V.not(V.eq('test'))),
      scope.match(V.and(V.eq('test'), V.eq('compile'))),
      scope.match(V.glob('r*')),
    ]
    const found = []
    for (const engine of [await factsSBOMStoreQueryEngine(composed), factsSBOMQueryEngine(documentText(document), read)]) {
      for (const test of tests) {
        found.push(await subjectPaths(answered(await engine.run(engine.compile(USES.where(test)))).value))
      }
    }
    const [use] = found[0] ?? []
    expect(use).toHaveLength(5)
    const each = [[use], [use], [], [use], [use], [], []]
    expect(found).toEqual([...each, ...each])
  })

  it('explains packages an overlay picks', async () => {
    const found = await engine()
    const tested = Q.nodes('package').intersect(USES.where(Q.overlay('maven.scope').eq('test')).ends().follow('subject'))
    const why = answered(await found.run(found.compile(Q.why(tested, 2, { total: true }))))
    expect(why.value).toEqual({
      sort: 'why',
      listings: [{ package: 0, chains: [[6, 2], [8, 2]], paths: [0, 1], total: 4 }],
    })
  })

  it('reads the unknown overlay as unresolved packages', async () => {
    const found = await engine()
    const result = await found.run(
      found.compile(
        USES.where(Q.overlay('socket.unknown').exists().on('package')).up(
          'member',
        ),
      ),
    )
    expect(result.problems).toEqual([{ kind: 'unresolved', nodes: [2] }])
    const members = answered(result)
    expect(await subjectPaths(members.value)).toEqual([
      [13, 12, 10],
      [13, 12, 11],
    ])
    expect(members.caveat).toEqual([2])
  })

  it('reads no overlay as unresolved unless the host names it', async () => {
    const found = await engine([])
    const result = await found.run(found.compile(USES.up('member')))
    expect(result.problems).toEqual([])
  })
})

// The main group reaches 4, which is unresolved; the workspace's unreached
// lists 5, which the host marks as the end of a member dependency it names.
const UNREACHED: unknown[] = [
  { type: 'package', id: 'x@1' },
  { type: 'package', id: 'y@1' },
  { type: 'package', id: 'z@1' },
  { type: 'dependency', package: 0 },
  { type: 'dependency', package: 1, unresolved: true },
  { type: 'dependency', package: 2 },
  { type: 'dependencyGroup', name: 'main', direct: [3, 4] },
  { type: 'member', key: '.', dependencyGroups: [6] },
  { type: 'workspace', root: 7, members: [7], unreached: [5] },
  { type: 'producer', tool: 't', workspaces: [8] },
]

describe('the caveat of a lowering', () => {
  async function unresolvedOf(query: Parameters<GraphQueryEngine['compile']>[0]): Promise<unknown> {
    const overlays = await FactsSBOMOverlays.load(JSON.stringify(factsSBOMOf(UNREACHED)), identity, REGISTRY)
    const numbering = await overlays.store.numbering()
    const node = (position: number) => numbering.nodeAt(position) ?? -1
    overlays.state('writtenAt', [9, 8, 7, 5].map(node), { file: 'a.lock' })
    const found = factsSBOMQueryEngine(documentText(factsSBOMOf(UNREACHED)), overlays, {
      unresolvedOverlays: ['writtenAt'],
    })
    return (await found.run(found.compile(query))).problems
  }

  it.each([
    ['every member', Q.subjects('member')],
    ['one member', Q.subjects('member', 'key', '.')],
    ['every workspace', Q.subjects('workspace')],
  ])('names what each walk of a member dependency passes, below %s', async (_, above) => {
    expect(await unresolvedOf(above.under('memberDependency'))).toEqual([{ kind: 'unresolved', nodes: [4, 5] }])
  })

  it('names only what the group walk passes for uses', async () => {
    expect(await unresolvedOf(Q.subjects('group').under('use'))).toEqual([{ kind: 'unresolved', nodes: [4] }])
  })
})

describe('a host mark on a member', () => {
  it('marks the module dependencies naming it', async () => {
    const overlays = await FactsSBOMOverlays.load(JSON.stringify(factsSBOMOf(DOC)), identity, REGISTRY)
    const numbering = await overlays.store.numbering()
    overlays.set('definedAt', [13, 12, 11].map(position => numbering.nodeAt(position) ?? -1), { file: 'd/pom.xml' })
    const found = factsSBOMQueryEngine(documentText(factsSBOMOf(DOC)), overlays, { unresolvedOverlays: ['definedAt'] })
    expect((await found.run(found.compile(USES))).problems).toEqual([{ kind: 'unresolved', nodes: [4] }])
  })
})

const PARTS = [1, 2, 3, 4, 5].flatMap(at => [`workspaces-${at}`, `modules-${at}`])
const PART_REGISTRY = CORPUS_REGISTRIES['facts-sbom']

type PartOverlays = FactsSBOMOverlays<string, Record<string, unknown>>

async function written(overlays: PartOverlays): Promise<string> {
  const pieces: string[] = []
  for await (const piece of overlays.chunks()) {
    pieces.push(piece)
  }
  return pieces.join('')
}

const COMPOSED_QUERIES: readonly (QueryExpr<GraphQuerySort> | GraphQueryNode)[] = [
  Q.variants(),
  Q.dependencies(Q.nodes('package')),
  Q.subjects('memberDependency').where(Q.overlay('declarations').exists()).ends(),
  Q.why(Q.nodes('package'), 2, { total: true }),
  Q.explain(Q.nodes('package'), ['declarations']),
]

async function answers(engine: GraphQueryEngine): Promise<unknown[]> {
  const found: unknown[] = []
  for (const query of COMPOSED_QUERIES) {
    found.push(answered(await engine.run(engine.compile(query))).value)
  }
  return found
}

describe('Composing part by part', () => {
  it('writes and answers as composing every part at once, in any order', async () => {
    const parts = await Promise.all(
      PARTS.map(name => FactsSBOMOverlays.load(readCorpus(`documents/${name}.json`), identity, PART_REGISTRY)),
    )
    const whole = await written(await composeFactsSBOMOverlays(PART_REGISTRY, identity, parts))
    const forward = parts.map((_, at) => at)
    const interleaved = [...forward.filter(at => at % 2 === 1), ...forward.filter(at => at % 2 === 0).toReversed()]
    for (const order of [forward, forward.toReversed(), interleaved]) {
      const composed: PartOverlays = new FactsSBOMOverlays(new FactsSBOMStore(identity), PART_REGISTRY)
      for (const at of order) {
        const part = parts[at]
        if (!part) {
          throw new Error(`No part ${at}`)
        }
        part.copyTo(composed, await composed.store.addStore(part.store))
        const text = await written(composed)
        const fromText = factsSBOMQueryEngine(
          new TextEncoder().encode(text),
          await FactsSBOMOverlays.load(text, identity, PART_REGISTRY),
        )
        expect(await composed.engineValues('declarations')).toBeDefined()
        expect(await answers(await factsSBOMStoreQueryEngine(composed))).toEqual(await answers(fromText))
      }
      expect(await written(composed)).toBe(whole)
    }
  })

  it('refuses values numbered after its store grew, never answering at shifted positions', async () => {
    const [first, second] = await Promise.all(
      ['workspaces-1', 'workspaces-2'].map(name =>
        FactsSBOMOverlays.load(readCorpus(`documents/${name}.json`), identity, PART_REGISTRY),
      ),
    )
    if (!first || !second) {
      throw new Error('Two parts')
    }
    const composed: PartOverlays = new FactsSBOMOverlays(new FactsSBOMStore(identity), PART_REGISTRY)
    first.copyTo(composed, await composed.store.addStore(first.store))
    const engine = await factsSBOMStoreQueryEngine(composed)
    second.copyTo(composed, await composed.store.addStore(second.store))
    const declared = Q.subjects('memberDependency').where(Q.overlay('declarations').exists()).ends()
    await expect(engine.run(engine.compile(declared))).rejects.toThrow(/numbered apart/)
  })
})
