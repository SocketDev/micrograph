import { describe, expect, it } from 'vitest'

import { MICRO_SBOM_SPEC } from '../../src/format/document.js'
import { Q } from '../../src/query/graph-query.js'
import { ATLAS, atlas } from '../helpers/test-atlas-docs.js'
import { FAILUREACCESS, dependenciesOf, exampleDoc, microSBOMSpecWithout } from '../helpers/test-domain.js'
import { nearTargets, referencePaths } from '../helpers/test-paths-reference.js'
import { queryEngine, refusal, subjectPaths, valueOf } from '../helpers/test-query.js'
import { randomModules } from '../helpers/test-utils.js'
import {
  fieldsAt,
  groupWalk,
  unreachedWalk,
  withUnresolved,
} from '../helpers/test-walk-reference.js'

import type { GraphSpec } from '../../src/graph/graph-spec.js'

const FAILUREACCESS_1 = 'pkg:maven/com.google.guava/failureaccess@1.0.1?type=jar'
const GUAVA = 'pkg:maven/com.google.guava/guava@33.0.0-jre?type=jar'
const JIMFS = 'pkg:maven/com.google.jimfs/jimfs@1.3.0?type=jar'

describe('dependents', () => {
  it('gives §10 the packages that bring a package in, per reading', async () => {
    const engine = queryEngine(MICRO_SBOM_SPEC, exampleDoc())
    const of = async (id: string, depth?: number, cross?: 'all') =>
      (await valueOf(engine, Q.dependents(Q.nodes('package', 'id', id), depth, cross), 'nodes')).value.nodes
    expect(await of(FAILUREACCESS_1)).toEqual([2, 3])
    expect(await of(FAILUREACCESS_1, 1)).toEqual([2])
    expect(await of(FAILUREACCESS)).toEqual([2])
    expect(await of(FAILUREACCESS, undefined, 'all')).toEqual([2])
  })

  it('searches the readings of what a workspace leaves unreached', async () => {
    const example = exampleDoc()
    const doc = example.map((record, at) => (at === 18 ? { ...fieldsAt(example, at), unreached: [7] } : record))
    const engine = queryEngine(MICRO_SBOM_SPEC, doc)
    const found = await valueOf(engine, Q.dependents(Q.nodes('package', 'id', FAILUREACCESS)), 'nodes')
    expect(found.value.nodes).toEqual([2, 3])
  })

  it('refuses a spec with no domain, packages of another kind and a depth below 1', async () => {
    const engine = queryEngine(MICRO_SBOM_SPEC, exampleDoc())
    expect(refusal(() => engine.compile(Q.dependents(Q.nodes('package'), 2, 'matching')))).toBeUndefined()
    expect(refusal(() => queryEngine(ATLAS, atlas()).compile(Q.dependents(Q.nodes('place'))))).toBe('spec')
    expect(refusal(() => engine.compile(Q.dependents(Q.nodes('member'))))).toBe('sort')
    expect(refusal(() => engine.compile(Q.dependents(Q.nodes('package'), 0)))).toBe('limit')
  })

  it('searches the domain walk alone where the domain binds no unreached walk', async () => {
    const example = exampleDoc()
    const doc = example.map((record, at) => (at === 18 ? { ...fieldsAt(example, at), unreached: [7] } : record))
    const of = async (spec: GraphSpec) =>
      (await valueOf(queryEngine(spec, doc), Q.dependents(Q.nodes('package', 'id', FAILUREACCESS)), 'nodes')).value.nodes
    expect(await of(MICRO_SBOM_SPEC)).toEqual([2, 3])
    expect(await of(microSBOMSpecWithout('unreached'))).toEqual([2])
  })

  it('leaves introducedBy as it is where the domain binds no unreached walk', async () => {
    const query = Q.introducedBy('use', Q.nodes('package', 'id', FAILUREACCESS), 'all')
    const uses = async (spec: GraphSpec) =>
      subjectPaths((await valueOf(queryEngine(spec, exampleDoc()), query, 'subjects')).value)
    const found = await uses(microSBOMSpecWithout('unreached'))
    expect(found).toEqual(await uses(MICRO_SBOM_SPEC))
    expect(found.length).toBeGreaterThan(0)
  })
})

describe('dependents, against brute force', () => {
  const seeds = Array.from({ length: 20 }, (_, at) => at + 1)

  it.each(seeds)('finds the packages that bring a package in, modules %i', async seed => {
    const modules = withUnresolved(randomModules(seed))
    const workspace = modules.findIndex((_, at) => fieldsAt(modules, at)['type'] === 'workspace')
    const unreached = modules.flatMap((_, at) =>
      fieldsAt(modules, at)['type'] === 'dependency' && at % 4 === seed % 4 ? [at] : [],
    )
    const doc = modules.map((record, at) => (at === workspace ? { ...fieldsAt(modules, at), unreached } : record))
    const engine = queryEngine(MICRO_SBOM_SPEC, doc)
    const isUnresolved = (node: number) => fieldsAt(doc, node)['unresolved'] === true
    const caveat = doc.flatMap((_, at) => (isUnresolved(at) ? [at] : []))
    const groups = groupWalk(doc)
    const workspaces = unreachedWalk(doc)
    for (const [pkg, dependencies] of dependenciesOf(doc)) {
      const targets = new Set(dependencies)
      const id = String(fieldsAt(doc, pkg)['id'])
      const unread = referencePaths(workspaces, workspaces.sources, dependencies, undefined, isUnresolved)
      for (const cross of [undefined, 'all', 'matching'] as const) {
        const readings = [
          [groups, referencePaths(groups, groups.sources, dependencies, cross, isUnresolved)],
          [workspaces, unread],
        ] as const
        for (const depth of [1, 2, undefined]) {
          const expected = new Set<number>()
          for (const [walk, paths] of readings) {
            for (const source of walk.sources) {
              const graph = paths.graph(source)
              if (!graph) {
                continue
              }
              for (const state of nearTargets(graph, targets, depth ?? Infinity, 'to')) {
                const subject = fieldsAt(doc, graph.states[state]?.[1] ?? -1)['package']
                if (typeof subject === 'number') {
                  expected.add(subject)
                }
              }
            }
          }
          const found = await valueOf(engine, Q.dependents(Q.nodes('package', 'id', id), depth, cross), 'nodes')
          expect(found.value.nodes, `${pkg} ${cross} ${depth}`).toEqual([...expected].sort((a, b) => a - b))
          expect(found.caveat).toEqual(caveat)
          expect(found.incomplete).toEqual(caveat.filter(node => fieldsAt(doc, node)['incomplete'] === true))
        }
      }
    }
  })
})

describe('dependencies', () => {
  it('gives §10 the packages a package brings in, per reading', async () => {
    const engine = queryEngine(MICRO_SBOM_SPEC, exampleDoc())
    const of = async (id: string, depth?: number, cross?: 'all') =>
      (await valueOf(engine, Q.dependencies(Q.nodes('package', 'id', id), depth, cross), 'nodes')).value.nodes
    expect(await of(JIMFS)).toEqual([0, 2])
    expect(await of(JIMFS, 1)).toEqual([2])
    expect(await of(GUAVA, undefined, 'all')).toEqual([0, 1])
    expect(await of(FAILUREACCESS)).toEqual([])
  })

  it('searches the readings of what a workspace leaves unreached', async () => {
    const example = exampleDoc()
    const doc = example.map((record, at) => (at === 18 ? { ...fieldsAt(example, at), unreached: [7] } : record))
    const engine = queryEngine(MICRO_SBOM_SPEC, doc)
    const found = await valueOf(engine, Q.dependencies(Q.nodes('package', 'id', JIMFS)), 'nodes')
    expect(found.value.nodes).toEqual([0, 1, 2])
  })
})

describe('dependencies, against brute force', () => {
  const seeds = Array.from({ length: 20 }, (_, at) => at + 1)

  it.each(seeds)('finds the packages a package brings in, modules %i', async seed => {
    const modules = withUnresolved(randomModules(seed, 2))
    const workspace = modules.findIndex((_, at) => fieldsAt(modules, at)['type'] === 'workspace')
    const unreached = modules.flatMap((_, at) =>
      fieldsAt(modules, at)['type'] === 'dependency' && at % 4 === seed % 4 ? [at] : [],
    )
    const doc = modules.map((record, at) => (at === workspace ? { ...fieldsAt(modules, at), unreached } : record))
    const engine = queryEngine(MICRO_SBOM_SPEC, doc)
    const isUnresolved = (node: number) => fieldsAt(doc, node)['unresolved'] === true
    const groups = groupWalk(doc)
    const workspaces = unreachedWalk(doc)
    for (const [pkg, dependencies] of dependenciesOf(doc)) {
      const targets = new Set(dependencies)
      const id = String(fieldsAt(doc, pkg)['id'])
      const unread = referencePaths(workspaces, workspaces.sources, dependencies, undefined, isUnresolved)
      for (const cross of [undefined, 'all', 'matching'] as const) {
        const read = [
          { walk: groups, paths: referencePaths(groups, groups.sources, dependencies, cross, isUnresolved) },
          { walk: workspaces, paths: unread },
        ]
        const caveat = [...new Set(read.flatMap(({ walk, paths }) => paths.caveat(walk.sources)))].sort((a, b) => a - b)
        const graphs = read.flatMap(({ walk, paths }) => walk.sources.map(source => paths.reading([source])))
        for (const depth of [1, 2, undefined]) {
          const expected = new Set<number>()
          for (const graph of graphs) {
            for (const state of nearTargets(graph, targets, depth ?? Infinity, 'from')) {
              const subject = fieldsAt(doc, graph.states[state]?.[1] ?? -1)['package']
              if (typeof subject === 'number') {
                expected.add(subject)
              }
            }
          }
          const found = await valueOf(engine, Q.dependencies(Q.nodes('package', 'id', id), depth, cross), 'nodes')
          expect(found.value.nodes, `${pkg} ${cross} ${depth}`).toEqual([...expected].sort((a, b) => a - b))
          expect(found.caveat).toEqual(caveat)
          expect(found.incomplete).toEqual(caveat.filter(node => fieldsAt(doc, node)['incomplete'] === true))
        }
      }
    }
  })
})
