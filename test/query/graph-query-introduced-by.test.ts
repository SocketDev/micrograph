import { describe, expect, it } from 'vitest'

import { FACTS_SBOM_SPEC } from '../../src/format/document.js'
import { Q } from '../../src/query/graph-query.js'
import { ATLAS, atlas } from '../helpers/test-atlas-docs.js'
import { FAILUREACCESS, dependenciesOf, factsSBOMSpecWithout } from '../helpers/test-domain.js'
import { referencePaths } from '../helpers/test-paths-reference.js'
import { queryEngine, refusal, subjectPaths, valueOf } from '../helpers/test-query.js'
import { randomModules } from '../helpers/test-utils.js'
import { fieldsAt, groupWalk, withUnresolved } from '../helpers/test-walk-reference.js'
import { RECORD_EXAMPLE } from '../helpers/test-record-example.js'

import type { GraphIntroduced } from '../../src/query/graph-query.js'

describe('introducedBy', () => {
  it('gives §10 the direct dependencies that bring a package in', async () => {
    const engine = queryEngine(FACTS_SBOM_SPEC, JSON.parse(RECORD_EXAMPLE))
    const packages = Q.nodes('package', 'id', FAILUREACCESS)
    const found = await valueOf(engine, Q.introducedBy('use', packages), 'subjects')
    expect(await subjectPaths(found.value)).toEqual([
      [19, 18, 15, 12, 6],
      [19, 18, 15, 14, 6],
    ])
  })

  it('leaves the paths answers of the same packages as on a fresh engine', async () => {
    const doc = JSON.parse(RECORD_EXAMPLE)
    const packages = Q.nodes('package', 'id', FAILUREACCESS)
    const paths = Q.paths('group', Q.nodes('dependencyGroup'), packages.listers('subject', 'dependency'))
    const warm = queryEngine(FACTS_SBOM_SPEC, doc)
    await valueOf(warm, Q.introducedBy('use', packages), 'subjects')
    const fresh = queryEngine(FACTS_SBOM_SPEC, doc)
    expect((await valueOf(warm, paths.count(), 'count')).value).toEqual((await valueOf(fresh, paths.count(), 'count')).value)
    expect((await valueOf(warm, paths.graph(), 'graph')).value).toEqual((await valueOf(fresh, paths.graph(), 'graph')).value)
  })

  it('refuses a spec with no domain and packages of another kind', async () => {
    const engine = queryEngine(FACTS_SBOM_SPEC, JSON.parse(RECORD_EXAMPLE))
    expect(refusal(() => engine.compile(Q.introducedBy('use', Q.nodes('package'))))).toBeUndefined()
    expect(refusal(() => queryEngine(ATLAS, atlas()).compile(Q.introducedBy('leg', Q.nodes('place'))))).toBe('spec')
    expect(refusal(() => engine.compile(Q.introducedBy('use', Q.nodes('member'))))).toBe('sort')
    expect(refusal(() => engine.compile(Q.introducedBy('member', Q.nodes('package'))))).toBe('sort')
  })

  it('refuses a domain that binds no uses, which why and dependents do not read', async () => {
    const doc = JSON.parse(RECORD_EXAMPLE)
    const bare = queryEngine(factsSBOMSpecWithout('uses'), doc)
    const full = queryEngine(FACTS_SBOM_SPEC, doc)
    expect(refusal(() => bare.compile(Q.introducedBy('use', Q.nodes('package'))))).toBe('spec')
    const packages = Q.nodes('package', 'id', FAILUREACCESS)
    const why = Q.why(packages, 3, { total: true })
    expect((await valueOf(bare, why, 'why')).value).toEqual((await valueOf(full, why, 'why')).value)
    const dependents = Q.dependents(packages)
    expect((await valueOf(bare, dependents, 'nodes')).value).toEqual((await valueOf(full, dependents, 'nodes')).value)
  })
})

describe('introducedBy, against brute force', () => {
  const seeds = Array.from({ length: 20 }, (_, at) => at + 1)

  it.each(seeds)('finds the uses that bring a third of the packages in, modules %i', async seed => {
    const doc = withUnresolved(randomModules(seed))
    const engine = queryEngine(FACTS_SBOM_SPEC, doc)
    const walk = groupWalk(doc)
    const dependencies = [...dependenciesOf(doc)].filter(([pkg]) => pkg % 3 === seed % 3)
    const ids = dependencies.map(([pkg]) => String(fieldsAt(doc, pkg)['id']))
    const targets = dependencies.flatMap(([, named]) => named).sort((a, b) => a - b)
    const isUnresolved = (node: number) => fieldsAt(doc, node)['unresolved'] === true
    const uses = await subjectPaths((await valueOf(engine, Q.subjects('use'), 'subjects')).value)
    const packages = Q.named('package', 'id', Q.param('ids'))
    const paths = referencePaths(walk, walk.sources, targets, isUnresolved)
    const expected = uses.filter(path => {
      const [group = -1, node = -1] = path.slice(-2)
      const on = paths.graph(group)?.states ?? []
      return walk.roots(group).includes(node) && on.some(([source, at]) => source === group && at === node)
    })
    const found = await valueOf(engine, Q.introducedBy('use', packages), 'subjects', { params: { ids } })
    expect(await subjectPaths(found.value)).toEqual(expected)
    expect(found.caveat).toEqual(paths.caveat(walk.sources))
    expect(found.incomplete).toEqual(found.caveat.filter(node => fieldsAt(doc, node)['incomplete'] === true))
  })
})

describe('introducedBy by package', () => {
  it.each([1, 2, 3, 4, 5, 6])('answers each package as introducedBy of it alone, modules %i', async seed => {
    const doc = withUnresolved(randomModules(seed))
    const engine = queryEngine(FACTS_SBOM_SPEC, doc)
    const packages = [...dependenciesOf(doc)].map(([pkg]) => pkg).sort((a, b) => a - b)
    const found = await valueOf(engine, Q.introducedByPackage(Q.nodes('package')), 'introducedBy')
    const expected: GraphIntroduced[] = []
    for (const pkg of packages) {
      const ids = [String(fieldsAt(doc, pkg)['id'])]
      const alone = await valueOf(engine, Q.introducedBy('use', Q.named('package', 'id', Q.param('ids'))), 'subjects', {
        params: { ids },
      })
      const uses = await subjectPaths(alone.value)
      if (uses.length > 0) {
        expected.push({ package: pkg, uses })
      }
    }
    expect(found.value.listings).toEqual(expected)
    const union = await valueOf(engine, Q.introducedBy('use', Q.nodes('package')), 'subjects')
    expect(found.caveat).toEqual(union.caveat)
  })
})
