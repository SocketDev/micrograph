import { describe, expect, it } from 'vitest'

import { MICRO_SBOM_SPEC } from '../../src/format/document.js'
import { Q } from '../../src/query/graph-query.js'
import { ATLAS, atlas } from '../helpers/test-atlas-docs.js'
import { FAILUREACCESS, dependenciesOf, example, microSBOMSpecWithout } from '../helpers/test-domain.js'
import { referencePaths } from '../helpers/test-paths-reference.js'
import { queryEngine, refusal, subjectPaths, valueOf } from '../helpers/test-query.js'
import { randomModules } from '../helpers/test-utils.js'
import { fieldsAt, groupWalk, withUnresolved } from '../helpers/test-walk-reference.js'

import type { GraphIntroduced } from '../../src/query/graph-query.js'

describe('introducedBy', () => {
  it('gives §10 the direct dependencies that bring a package in', async () => {
    const engine = queryEngine(MICRO_SBOM_SPEC, JSON.parse(example('micro-sbom.md')))
    const packages = Q.nodes('package', 'id', FAILUREACCESS)
    const crossed = await valueOf(engine, Q.introducedBy('use', packages, 'all'), 'subjects')
    expect(await subjectPaths(crossed.value)).toEqual([
      [19, 18, 15, 12, 6],
      [19, 18, 15, 14, 6],
      [19, 18, 16, 13, 8],
    ])
    const uncrossed = await valueOf(engine, Q.introducedBy('use', packages), 'subjects')
    expect(await subjectPaths(uncrossed.value)).toEqual([
      [19, 18, 15, 12, 6],
      [19, 18, 15, 14, 6],
    ])
  })

  it('leaves the paths answers of the same packages as on a fresh engine', async () => {
    const doc = JSON.parse(example('micro-sbom.md'))
    const packages = Q.nodes('package', 'id', FAILUREACCESS)
    const paths = Q.paths('group', Q.nodes('dependencyGroup'), packages.listers('subject', 'dependency'))
    const warm = queryEngine(MICRO_SBOM_SPEC, doc)
    await valueOf(warm, Q.introducedBy('use', packages), 'subjects')
    const fresh = queryEngine(MICRO_SBOM_SPEC, doc)
    expect((await valueOf(warm, paths.count(), 'count')).value).toEqual((await valueOf(fresh, paths.count(), 'count')).value)
    expect((await valueOf(warm, paths.graph(), 'graph')).value).toEqual((await valueOf(fresh, paths.graph(), 'graph')).value)
  })

  it('refuses a spec with no domain and packages of another kind', async () => {
    const engine = queryEngine(MICRO_SBOM_SPEC, JSON.parse(example('micro-sbom.md')))
    expect(refusal(() => engine.compile(Q.introducedBy('use', Q.nodes('package'))))).toBeUndefined()
    expect(refusal(() => queryEngine(ATLAS, atlas()).compile(Q.introducedBy('leg', Q.nodes('place'))))).toBe('spec')
    expect(refusal(() => engine.compile(Q.introducedBy('use', Q.nodes('member'))))).toBe('sort')
    expect(refusal(() => engine.compile(Q.introducedBy('member', Q.nodes('package'))))).toBe('sort')
  })

  it('refuses a domain that binds no uses, which why and dependents do not read', async () => {
    const doc = JSON.parse(example('micro-sbom.md'))
    const bare = queryEngine(microSBOMSpecWithout('uses'), doc)
    const full = queryEngine(MICRO_SBOM_SPEC, doc)
    expect(refusal(() => bare.compile(Q.introducedBy('use', Q.nodes('package'))))).toBe('spec')
    const packages = Q.nodes('package', 'id', FAILUREACCESS)
    const why = Q.why(packages, 3, { cross: 'all', total: true })
    expect((await valueOf(bare, why, 'why')).value).toEqual((await valueOf(full, why, 'why')).value)
    const dependents = Q.dependents(packages)
    expect((await valueOf(bare, dependents, 'nodes')).value).toEqual((await valueOf(full, dependents, 'nodes')).value)
  })
})

describe('introducedBy, against brute force', () => {
  const seeds = Array.from({ length: 20 }, (_, at) => at + 1)

  it.each(seeds)('finds the uses that bring a third of the packages in, modules %i', async seed => {
    const doc = withUnresolved(randomModules(seed))
    const engine = queryEngine(MICRO_SBOM_SPEC, doc)
    const walk = groupWalk(doc)
    const dependencies = [...dependenciesOf(doc)].filter(([pkg]) => pkg % 3 === seed % 3)
    const ids = dependencies.map(([pkg]) => String(fieldsAt(doc, pkg)['id']))
    const targets = dependencies.flatMap(([, named]) => named).sort((a, b) => a - b)
    const isUnresolved = (node: number) => fieldsAt(doc, node)['unresolved'] === true
    const uses = await subjectPaths((await valueOf(engine, Q.subjects('use'), 'subjects')).value)
    const packages = Q.named('package', 'id', Q.param('ids'))
    for (const cross of [undefined, 'all', 'matching'] as const) {
      const paths = referencePaths(walk, walk.sources, targets, cross, isUnresolved)
      const expected = uses.filter(path => {
        const [group = -1, node = -1] = path.slice(-2)
        const on = paths.graph(group)?.states ?? []
        return walk.roots(group).includes(node) && on.some(([source, at]) => source === group && at === node)
      })
      const found = await valueOf(engine, Q.introducedBy('use', packages, cross), 'subjects', { params: { ids } })
      expect(await subjectPaths(found.value)).toEqual(expected)
      expect(found.caveat).toEqual(paths.caveat(walk.sources))
      expect(found.incomplete).toEqual(found.caveat.filter(node => fieldsAt(doc, node)['incomplete'] === true))
    }
  })
})

describe('introducedBy by package', () => {
  it.each([1, 2, 3, 4, 5, 6])('answers each package as introducedBy of it alone, modules %i', async seed => {
    const doc = withUnresolved(randomModules(seed))
    const engine = queryEngine(MICRO_SBOM_SPEC, doc)
    const packages = [...dependenciesOf(doc)].map(([pkg]) => pkg).sort((a, b) => a - b)
    for (const cross of [undefined, 'all', 'matching'] as const) {
      const found = await valueOf(engine, Q.introducedByPackage(Q.nodes('package'), cross), 'introducedBy')
      const expected: GraphIntroduced[] = []
      for (const pkg of packages) {
        const ids = [String(fieldsAt(doc, pkg)['id'])]
        const alone = await valueOf(engine, Q.introducedBy('use', Q.named('package', 'id', Q.param('ids')), cross), 'subjects', {
          params: { ids },
        })
        const uses = await subjectPaths(alone.value)
        if (uses.length > 0) {
          expected.push({ package: pkg, uses })
        }
      }
      expect(found.value.listings).toEqual(expected)
      const union = await valueOf(engine, Q.introducedBy('use', Q.nodes('package'), cross), 'subjects')
      expect(found.caveat).toEqual(union.caveat)
    }
  })
})
