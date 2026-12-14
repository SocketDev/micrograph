import { describe, expect, it } from 'vitest'

import { MICRO_SBOM_SPEC } from '../../src/format/document.js'
import { type GraphOverlayView, Q } from '../../src/query/graph-query.js'
import { MicroSBOMOverlays } from '../../src/overlay/overlay.js'
import { MICRO_SBOM_OVERLAYS } from '../../src/overlay/overlay-registry.js'
import { ATLAS, atlas } from '../helpers/test-atlas-docs.js'
import { FAILUREACCESS, dependenciesOf, exampleDoc } from '../helpers/test-domain.js'
import { referencePaths } from '../helpers/test-paths-reference.js'
import { queryEngine, queryPaths, refusal, valueOf } from '../helpers/test-query.js'
import { identity, randomModules } from '../helpers/test-utils.js'
import { type ReferenceWalk, fieldsAt, groupWalk, withUnresolved } from '../helpers/test-walk-reference.js'
import { RECORD_EXAMPLE } from '../helpers/test-record-example.js'

import type { GraphStateAttribution, NodesExpr } from '../../src/query/graph-query.js'
import type { GraphOverlaySpec } from '../../src/overlay/overlay-registry.js'

const PACKAGE = Q.nodes('package', 'id', FAILUREACCESS)

async function example() {
  const text = RECORD_EXAMPLE
  const doc = JSON.parse(text)
  const overlays = await MicroSBOMOverlays.load(text, identity, MICRO_SBOM_OVERLAYS)
  return queryEngine(MICRO_SBOM_SPEC, doc, { overlays })
}

describe('explain', () => {
  it('gives §10 the states on a path to a package, with the overlays on them', async () => {
    const engine = await example()
    const declared = { overlay: 'declarations', subject: [19, 18, 15, 6], value: { end: 961, file: 'a/pom.xml', start: 812 } }
    const definedAt = { overlay: 'definedAt', subject: [19, 18, 15], value: { file: 'a/pom.xml' } }
    const attributions = [
      { state: 1, ...declared },
      { state: 1, ...definedAt },
      { state: 3, ...declared },
      { state: 3, ...definedAt },
    ]
    const states = [[12, 5], [12, 6], [14, 5], [14, 6]]
    expect((await valueOf(engine, Q.explain(PACKAGE, ['declarations', 'definedAt']), 'explain')).value.listings).toEqual([
      { package: 1, states, edges: [[1, 0], [3, 2]], attributions },
    ])
  })

  it('refuses overlays ending in no node of the walk, and what why refuses', async () => {
    const engine = await example()
    expect(refusal(() => engine.compile(Q.explain(PACKAGE, ['definedAt', 'declarations', 'writtenAt'])))).toBeUndefined()
    expect(refusal(() => engine.compile(Q.explain(PACKAGE, ['environment'])))).toBe('sort')
    expect(refusal(() => engine.compile(Q.explain(PACKAGE, ['producer'])))).toBe('sort')
    expect(refusal(() => engine.compile(Q.explain(PACKAGE, ['missing'])))).toBe('overlay')
    expect(refusal(() => engine.compile(Q.explain(PACKAGE, ['definedAt', 'declarations', 'definedAt'])))).toBe('overlay')
    expect(refusal(() => engine.compile(Q.explain(Q.nodes('member'))))).toBe('sort')
    expect(refusal(() => engine.compile(Q.explain(PACKAGE, [], { sources: Q.nodes('dependency') })))).toBe('sort')
    expect(refusal(() => queryEngine(ATLAS, atlas()).compile(Q.explain(Q.nodes('place'))))).toBe('spec')
  })

  it('needs overlays only when it names one', async () => {
    const engine = queryEngine(MICRO_SBOM_SPEC, exampleDoc())
    expect(refusal(() => engine.compile(Q.explain(PACKAGE, ['definedAt'])))).toBe('overlay')
    const [listing] = (await valueOf(engine, Q.explain(PACKAGE), 'explain')).value.listings
    expect(listing?.states).toEqual([[12, 5], [12, 6], [14, 5], [14, 6]])
    expect(listing?.attributions).toEqual([])
  })
})

const KINDS: Readonly<Record<string, string>> = {
  'test.use': 'use',
  'test.read': 'memberDependency',
  'test.member': 'member',
  'test.group': 'group',
}

function jsonSpec(name: string): GraphOverlaySpec<unknown> | undefined {
  const subject = KINDS[name]
  return subject === undefined ? undefined : { subject, repeatable: true, value: { type: 'json' } }
}

type Values = Map<string, (readonly [path: readonly number[], value: unknown])[]>

function overlayView(values: Values): GraphOverlayView {
  return {
    revision: 1,
    specOf: jsonSpec,
    forEachText: async (name, visit) => {
      for (const [path, value] of values.get(name) ?? []) {
        visit(path, JSON.stringify(value))
      }
    },
  }
}

function key(path: readonly number[]): string {
  return path.join(',')
}

type State = readonly [source: number, node: number]

// §1's reading graph by explicit states: those reachable from a source's roots that reach
// a target, and the edges between them.
function onPath(walk: ReferenceWalk, sources: readonly number[], targets: readonly number[]): { states: State[]; edges: number[][] } {
  const next = (source: number, node: number): State[] => walk.steps(source, node).map((child): State => [source, child])
  const isSource = new Set(walk.sources)
  const forward = new Map<string, State>()
  const walking: State[] = []
  const visit = (state: State) => {
    if (!forward.has(key(state))) {
      forward.set(key(state), state)
      walking.push(state)
    }
  }
  for (const source of sources) {
    for (const group of isSource.has(source) ? [source] : walk.owned(source)) {
      walk.roots(group).forEach(root => visit([group, root]))
    }
  }
  const back = new Map<string, State[]>()
  for (let state = walking.pop(); state; state = walking.pop()) {
    for (const to of next(...state)) {
      back.set(key(to), [...(back.get(key(to)) ?? []), state])
      visit(to)
    }
  }
  const wanted = new Set(targets)
  const kept = new Map([...forward].filter(([, [, node]]) => wanted.has(node)))
  const leading = [...kept.values()]
  for (let state = leading.pop(); state; state = leading.pop()) {
    for (const from of back.get(key(state)) ?? []) {
      if (!kept.has(key(from))) {
        kept.set(key(from), from)
        leading.push(from)
      }
    }
  }
  const states = [...kept.values()].sort((a, b) => a[0] - b[0] || a[1] - b[1])
  const at = new Map(states.map((state, index) => [key(state), index]))
  const edges: number[][] = []
  for (const [from, state] of states.entries()) {
    for (const to of next(...state)) {
      const index = at.get(key(to))
      if (index !== undefined) {
        edges.push([from, index])
      }
    }
  }
  edges.sort((a, b) => (a[0] ?? 0) - (b[0] ?? 0) || (a[1] ?? 0) - (b[1] ?? 0))
  return { states, edges }
}

describe('explain, against brute force', () => {
  const seeds = Array.from({ length: 20 }, (_, at) => at + 1)

  it.each(seeds)('lists the states on paths and the overlays agreeing with them, modules %i', async seed => {
    const doc = withUnresolved(randomModules(seed))
    const type = (at: number) => fieldsAt(doc, at)['type']
    const plain = queryEngine(MICRO_SBOM_SPEC, doc)
    const values: Values = new Map()
    const ranks = new Map<string, Map<string, number>>()
    for (const [name, kind] of Object.entries(KINDS)) {
      const subjects = await queryPaths(plain, Q.subjects(kind))
      ranks.set(name, new Map(subjects.map((path, at) => [key(path), at])))
      const listed = new Set(subjects.map(key))
      const strays = subjects.flatMap((path, at) => {
        const stray = [path[1] ?? -1, ...path.slice(1)]
        return listed.has(key(stray)) ? [] : [[stray, { name, stray: at }] as const]
      })
      values.set(name, [
        ...subjects.flatMap((path, at) => ((at + seed) % 3 ? [[path, { name, at }] as const] : [])).reverse(),
        ...strays,
      ])
    }
    const engine = queryEngine(MICRO_SBOM_SPEC, doc, { overlays: overlayView(values) })
    const isUnresolved = (node: number) => fieldsAt(doc, node)['unresolved'] === true
    const walk = groupWalk(doc)
    const of = (kind: string, field?: string, value?: string) =>
      doc.flatMap((_, at) => (type(at) === kind && (field === undefined || fieldsAt(doc, at)[field] === value) ? [at] : []))
    const choices: (readonly [NodesExpr | undefined, readonly number[]])[] = [
      [undefined, of('member')],
      [
        Q.nodes('member', 'key', 'm0').union(Q.nodes('dependencyGroup', 'name', 'test')),
        [...of('member', 'key', 'm0'), ...of('dependencyGroup', 'name', 'test')].sort((a, b) => a - b),
      ],
      [Q.nodes('dependencyGroup'), of('dependencyGroup')],
    ]
    const overlays = Object.keys(KINDS)
    const explain = (packages: NodesExpr, query: NodesExpr | undefined) =>
      valueOf(engine, Q.explain(packages, overlays, query === undefined ? {} : { sources: query }), 'explain')
    const together = new Map<string, { package: number }[]>()
    for (const [pkg, dependencies] of dependenciesOf(doc)) {
      const id = String(fieldsAt(doc, pkg)['id'])
      for (const [query, sources] of choices) {
        const paths = referencePaths(walk, sources, dependencies, isUnresolved)
        const { states: ordered, edges: expectedEdges } = onPath(walk, sources, dependencies)
        const index = new Set(ordered.map(key))
        const listed = [...sources].flatMap(source =>
          [...(paths.listings(source, 1e6)?.values() ?? [])].flat(2).map(key),
        )
        expect(listed.filter(state => !index.has(state))).toEqual([])
        const owning = new Map<number, Set<number>>()
        const own = (group: number, member: number) => owning.set(group, (owning.get(group) ?? new Set()).add(member))
        const groups = new Set(ordered.map(([group]) => group))
        for (const source of sources) {
          if (type(source) === 'dependencyGroup' && groups.has(source)) {
            for (const member of of('member').filter(member => walk.owned(member).includes(source))) {
              own(source, member)
            }
          }
          for (const group of walk.owned(source)) {
            if (groups.has(group)) {
              own(group, source)
            }
          }
        }
        const attributions: GraphStateAttribution[] = []
        for (const [state, [group, node]] of ordered.entries()) {
          const members = owning.get(group) ?? new Set()
          const root = walk.roots(group).includes(node)
          for (const overlay of overlays) {
            const rank = ranks.get(overlay)
            const agreeing = (values.get(overlay) ?? []).filter(([path]) => {
              if (!rank?.has(key(path))) {
                return false
              }
              const last = path.at(-1) ?? -1
              const anchored =
                type(last) === 'dependency'
                  ? last === node
                  : root && (type(last) === 'dependencyGroup' ? last === group : members.has(last))
              return (
                anchored &&
                path.every(at =>
                  type(at) === 'dependencyGroup' ? at === group : type(at) === 'member' ? members.has(at) : true,
                )
              )
            })
            agreeing.sort(([a], [b]) => (rank?.get(key(a)) ?? 0) - (rank?.get(key(b)) ?? 0))
            for (const [subject, value] of agreeing) {
              attributions.push({ state, overlay, subject, value })
            }
          }
        }
        const found = await explain(Q.nodes('package', 'id', id), query)
        const expected = ordered.length
          ? [{ package: pkg, states: ordered, edges: expectedEdges, attributions }]
          : []
        expect(found.value.listings, `${pkg} ${key(sources)}`).toEqual(expected)
        expect(found.caveat).toEqual(paths.caveat(sources))
        together.set(key(sources), [...(together.get(key(sources)) ?? []), ...expected])
      }
    }
    const lone = of('package').find(pkg => !dependenciesOf(doc).has(pkg))
    for (const [query, sources] of choices) {
      const caveat = referencePaths(walk, sources, [], isUnresolved).caveat(sources)
      const found = await explain(Q.nodes('package'), query)
      expect(found.value.listings).toEqual([...(together.get(key(sources)) ?? [])].sort((a, b) => a.package - b.package))
      expect(found.caveat).toEqual(caveat)
      if (lone !== undefined) {
        const alone = await explain(Q.nodes('package', 'id', String(fieldsAt(doc, lone)['id'])), query)
        expect(alone.value.listings).toEqual([])
        expect(alone.caveat).toEqual(caveat)
      }
    }
  })
})

describe('explain, on values that hold no JSON', () => {
  function textView(texts: Map<string, (readonly [readonly number[], string])[]>): GraphOverlayView {
    return {
      revision: 1,
      specOf: jsonSpec,
      forEachText: async (name, visit) => {
        for (const [path, text] of texts.get(name) ?? []) {
          visit(path, text)
        }
      },
    }
  }

  it('fails at the first in attribution order, and ignores those on no subject', async () => {
    const doc = withUnresolved(randomModules(3))
    const plain = queryEngine(MICRO_SBOM_SPEC, doc)
    const overlays = ['test.use', 'test.member']
    const texts = new Map<string, (readonly [readonly number[], string])[]>()
    for (const name of overlays) {
      const subjects = await queryPaths(plain, Q.subjects(KINDS[name] ?? ''))
      texts.set(
        name,
        subjects.map((path, at) => [path, JSON.stringify({ at })] as const),
      )
    }
    const query = Q.explain(Q.nodes('package'), overlays)
    const valid = await valueOf(queryEngine(MICRO_SBOM_SPEC, doc, { overlays: textView(texts) }), query, 'explain')
    const attributions = valid.value.listings.flatMap(listing => listing.attributions)
    const [first] = attributions
    const later = attributions.find(each => each.overlay !== first?.overlay)
    expect(first).toBeDefined()
    expect(later).toBeDefined()
    const broken = (attribution: GraphStateAttribution) => [attribution.subject, '{'] as const
    const strays = new Map(texts)
    for (const name of overlays) {
      const stray = (texts.get(name) ?? []).map(([path]) => [[-1, ...path.slice(1)], '{'] as const)
      strays.set(name, [...(texts.get(name) ?? []), ...stray])
    }
    const tolerant = queryEngine(MICRO_SBOM_SPEC, doc, { overlays: textView(strays) })
    expect((await valueOf(tolerant, query, 'explain')).value.listings).toEqual(valid.value.listings)
    const malformed = new Map(texts)
    for (const each of [later, first]) {
      if (each !== undefined) {
        malformed.set(each.overlay, [...(malformed.get(each.overlay) ?? []), broken(each)])
      }
    }
    const failing = queryEngine(MICRO_SBOM_SPEC, doc, { overlays: textView(malformed) })
    await expect(failing.run(failing.compile(query))).rejects.toThrow(`Overlay ${first?.overlay} holds no JSON`)
  })
})
