import { describe, expect, it } from 'vitest'

import { MICRO_SBOM_HEADER, MICRO_SBOM_SPEC } from '../format/document.js'
import { Q, type GraphWhyListing } from './graph-query.js'
import { ATLAS, atlas } from '../testing/test-atlas-docs.js'
import { chainedPaths, expandedPaths, referencePaths, referenceWhy } from '../testing/test-paths-reference.js'
import { queryEngine, refusal, valueOf } from '../testing/test-query.js'
import { dependencyLayers, randomModules } from '../testing/test-utils.js'
import { FAILUREACCESS, dependenciesOf, example } from '../testing/test-domain.js'
import { fieldsAt, groupWalk, withUnresolved } from '../testing/test-walk-reference.js'


// §10 with b's main group unresolved and a's test group incomplete.
function flaggedExample() {
  const doc: unknown[] = JSON.parse(example('micro-sbom.md'))
  const flags = new Map<number, object>([
    [14, { unresolved: true }],
    [15, { unresolved: true, incomplete: true }],
  ])
  return queryEngine(MICRO_SBOM_SPEC, doc.map((record, at) => ({ ...fieldsAt(doc, at), ...flags.get(at) })))
}

const states = (listings: readonly GraphWhyListing[]) => {
  const paths = expandedPaths(listings)
  return listings.map((listing, at) => ({
    package: listing.package,
    ...(listing.source === undefined ? {} : { source: listing.source }),
    paths: paths[at],
    ...(listing.total === undefined ? {} : { total: Number(listing.total) }),
  }))
}

type Sources = ReturnType<typeof Q.nodes> | undefined

async function matchesReference(doc: unknown[], cross: 'all' | 'matching' | undefined, sources: Sources, ks: readonly number[]) {
  const engine = queryEngine(MICRO_SBOM_SPEC, doc)
  const from = (await valueOf(engine, sources ?? Q.nodes('member'), 'nodes')).value.nodes
  const dependencies = dependenciesOf(doc)
  const targets = [...dependencies.values()].flat().sort((a, b) => a - b)
  const isUnresolved = (node: number) => fieldsAt(doc, node)['unresolved'] === true
  const paths = referencePaths(groupWalk(doc), from, targets, cross, isUnresolved)
  const caveat = paths.caveat(from)
  const reference = referenceWhy(paths, from, dependencies, 200_000)
  if (!reference) {
    return false
  }
  for (const bySource of [false, true]) {
    const expected = bySource ? reference.bySource : reference.together
    for (const k of ks) {
      const options = { ...(sources ? { sources } : {}), ...(cross ? { cross } : {}), total: true, bySource }
      const why = await valueOf(engine, Q.why(Q.nodes('package'), k, options), 'why')
      expect(states(why.value.listings)).toEqual(
        expected.map(listing => ({ ...listing, paths: listing.paths.slice(0, k), total: listing.paths.length })),
      )
      expect(why.value.listings.map(({ chains, paths }) => ({ chains, paths }))).toEqual(
        chainedPaths(expected.map(listing => listing.paths.slice(0, k))),
      )
      expect(why.caveat).toEqual(caveat)
      expect(why.incomplete).toEqual(caveat.filter(node => fieldsAt(doc, node)['incomplete'] === true))
    }
  }
  return true
}

describe('why', () => {
  it('gives §10 why a package is present', async () => {
    const doc: unknown[] = JSON.parse(example('micro-sbom.md'))
    const engine = queryEngine(MICRO_SBOM_SPEC, doc)
    const packages = Q.nodes('package', 'id', FAILUREACCESS)
    const all = await valueOf(engine, Q.why(packages, 3, { cross: 'all', total: true, bySource: true }), 'why')
    expect(all.value.listings).toEqual(JSON.parse(example('query-language.md')))
    const matching = await valueOf(engine, Q.why(packages, 3, { cross: 'matching', total: true, bySource: true }), 'why')
    expect(matching.value.listings.map(({ source, total }) => [source, total])).toEqual([
      [16, 2],
      [17, 1],
    ])
  })

  it('reports the flagged groups it reads, apart by whether more exist', async () => {
    const engine = flaggedExample()
    const problems = async (cross: 'all' | 'matching') =>
      (await engine.run(engine.compile(Q.why(Q.nodes('package', 'id', FAILUREACCESS), 1, { sources: Q.nodes('member', 'key', 'org.example:b'), cross })))).problems
    expect(await problems('all')).toEqual([
      { kind: 'unresolved', nodes: [14] },
      { kind: 'incomplete', nodes: [15] },
    ])
    expect(await problems('matching')).toEqual([{ kind: 'unresolved', nodes: [14] }])
  })

  it('reports flagged groups for the uses it reads, and not for steps, which read no roots', async () => {
    const engine = flaggedExample()
    const problems = async (query: Parameters<typeof engine.compile>[0]) => (await engine.run(engine.compile(query))).problems
    expect(await problems(Q.subjects('use'))).toEqual([
      { kind: 'unresolved', nodes: [14] },
      { kind: 'incomplete', nodes: [15] },
    ])
    expect(await problems(Q.subjects('use', 'name', 'test'))).toEqual(await problems(Q.subjects('use')))
    expect(await problems(Q.steps('group', Q.nodes('dependencyGroup')))).toEqual([])
    expect(await problems(Q.reverseSteps('group', Q.nodes('dependency')))).toEqual([])
  })

  it('reads every member by default, and leaves out totals not asked for', async () => {
    const doc: unknown[] = JSON.parse(example('micro-sbom.md'))
    const engine = queryEngine(MICRO_SBOM_SPEC, doc)
    const packages = Q.nodes('package')
    const members = await valueOf(engine, Q.why(packages, 5, { sources: Q.nodes('member'), cross: 'all' }), 'why')
    const unnamed = await valueOf(engine, Q.why(packages, 5, { cross: 'all' }), 'why')
    expect(unnamed.value).toEqual(members.value)
    expect(unnamed.value.listings.length).toBeGreaterThan(0)
    expect(unnamed.value.listings.every(listing => !('total' in listing) && !('source' in listing))).toBe(true)
  })

  it('refuses a spec with no domain, packages of another kind, sources of no walk, and a bad k', async () => {
    const packages = Q.nodes('package')
    const engine = queryEngine(MICRO_SBOM_SPEC, JSON.parse(example('micro-sbom.md')))
    expect(refusal(() => engine.compile(Q.why(packages, 1, { sources: Q.nodes('member') })))).toBeUndefined()
    expect(refusal(() => queryEngine(ATLAS, atlas()).compile(Q.why(Q.nodes('place'), 1)))).toBe('spec')
    expect(refusal(() => engine.compile(Q.why(Q.nodes('member'), 1)))).toBe('sort')
    expect(refusal(() => engine.compile(Q.why(packages, 1, { sources: Q.nodes('dependency') })))).toBe('sort')
    expect(refusal(() => engine.compile(Q.why(packages, 0)))).toBe('limit')
  })

  it('lists paths through parallel entries once per copy, cut by k', async () => {
    // Each group reads 7 as 6, so 8 has two entries to 6, which reaches 3 through 4 and through 5.
    const doc: unknown[] = [
      MICRO_SBOM_HEADER,
      { type: 'package', id: 't@1' },
      { type: 'package', id: 'p@1' },
      { type: 'dependency', package: 1 },
      { type: 'dependency', package: 2, dependsOn: [3] },
      { type: 'dependency', package: 2, dependsOn: [3] },
      { type: 'dependency', package: 2, dependsOn: [4, 5] },
      { type: 'dependency', package: 2 },
      { type: 'dependency', package: 2, dependsOn: [6, 7] },
      { type: 'replacement', from: 7, to: 6 },
      { type: 'dependencyGroup', name: 'main', direct: [8], replacements: [9] },
      { type: 'dependencyGroup', name: 'main', direct: [8], replacements: [9] },
      { type: 'member', key: 'm', dependencyGroups: [10] },
      { type: 'member', key: 'n', dependencyGroups: [11] },
      { type: 'workspace', root: 12, members: [12, 13] },
      { type: 'producer', tool: 't', workspaces: [14] },
    ]
    const why = await valueOf(queryEngine(MICRO_SBOM_SPEC, doc), Q.why(Q.nodes('package', 'id', 't@1'), 3), 'why')
    const [c, d] = [[8, 6, 4, 3], [8, 6, 5, 3]].map(nodes => nodes.map(node => [10, node]))
    expect(expandedPaths(why.value.listings)).toEqual([[c, c, d]])
    expect(await matchesReference(doc, undefined, undefined, [1, 2, 3, 4])).toBe(true)
  })

  it('bounds its listing before listing', async () => {
    const engine = queryEngine(MICRO_SBOM_SPEC, dependencyLayers(80))
    const budget = 1e6
    const failed = await engine.run(engine.compile(Q.why(Q.nodes('package', 'id', 'x@1'), 1e9)), { budget })
    expect(failed).toMatchObject({
      ok: false,
      error: { kind: 'steps', message: expect.stringMatching(/^These paths need up to 163000000000 steps;/) },
    })
    expect(failed.stats.steps).toBeLessThan(budget)
    const first = await valueOf(engine, Q.why(Q.nodes('package', 'id', 'x@1'), 3), 'why', { budget })
    expect(first.value.listings.map(listing => listing.paths.length)).toEqual([3])
  })
})

describe('why, against brute force', () => {
  const cases = Array.from({ length: 20 }, (_, at) => at + 1).flatMap(seed => {
    const doc = withUnresolved(randomModules(seed))
    return ([undefined, 'all', 'matching'] as const).flatMap(cross =>
      [undefined, Q.nodes('dependencyGroup')].map(sources => ({
        label: `modules ${seed}, ${cross ?? 'uncrossed'}, from ${sources ? 'groups' : 'members'}`,
        doc,
        cross,
        sources,
      })),
    )
  })
  let searched = 0

  it.each(cases)('lists each package’s first paths, $label', async ({ doc, cross, sources }) => {
    if (await matchesReference(doc, cross, sources, [1, 3, 1000])) {
      searched++
    }
  })

  it('lists against the search for most cases', () => {
    expect(searched).toBeGreaterThan(cases.length / 2)
  })
})
