import { describe, expect, it } from 'vitest'

import { MICRO_SBOM_SPEC } from '../format/document.js'
import { Q } from './graph-query.js'
import { ATLAS, atlas } from '../testing/test-atlas-docs.js'
import { FAILUREACCESS, dependenciesOf, exampleDoc, microSBOMSpecWithout } from '../testing/test-domain.js'
import { type ReferenceGraph, referencePaths } from '../testing/test-paths-reference.js'
import { queryEngine, refusal, subjectPaths, valueOf } from '../testing/test-query.js'
import { randomModules } from '../testing/test-utils.js'
import {
  fieldsAt,
  groupWalk,
  stepsReference,
  transposed,
  unreachedWalk,
  withUnresolved,
} from '../testing/test-walk-reference.js'

const FAILUREACCESS_1 = 'pkg:maven/com.google.guava/failureaccess@1.0.1?type=jar'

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

  it('refuses a domain that binds no unreached readings, which introducedBy does not read', async () => {
    const bare = queryEngine(microSBOMSpecWithout('unreached'), exampleDoc())
    const full = queryEngine(MICRO_SBOM_SPEC, exampleDoc())
    expect(refusal(() => bare.compile(Q.dependents(Q.nodes('package'))))).toBe('spec')
    const query = Q.introducedBy('use', Q.nodes('package', 'id', FAILUREACCESS), 'all')
    const found = await subjectPaths((await valueOf(bare, query, 'subjects')).value)
    expect(found).toEqual(await subjectPaths((await valueOf(full, query, 'subjects')).value))
    expect(found.length).toBeGreaterThan(0)
  })
})

function bringing(graph: ReferenceGraph, targets: ReadonlySet<number>, depth = Infinity): number[] {
  const edges = new Map<number, number[]>()
  for (const [from, to] of graph.edges) {
    edges.set(from, [...(edges.get(from) ?? []), to])
  }
  const ends = graph.states.flatMap(([, node], at) => (targets.has(node) ? [at] : []))
  return stepsReference(transposed(edges), ends, depth, graph.states.length)
}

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
              for (const state of bringing(graph, targets, depth)) {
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
