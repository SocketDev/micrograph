import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

import { describe, expect, it } from 'vitest'

import { RICH_SBOM_SPEC } from '../format/document.js'
import { randomModules } from '../testing/test-utils.js'
import { graphQueryRecords } from './graph-query-model.js'
import {
  GRAPH_QUERY_NATIVE_VERSION,
  GraphQueryNativeEngine,
  loadGraphQueryNative,
} from './graph-query-native.js'
import { GraphQueryEngine, Q } from './graph-query.js'

import type { GraphSubjectSet } from './graph-query-subjects.js'
import type { GraphQueryResult, GraphQuerySort, GraphQueryValue, QueryExpr } from './graph-query.js'
import type { NativeQueryResult } from './graph-query-native.js'

const path = process.env['RICH_SBOM_NATIVE']
const native = path ? loadGraphQueryNative(path) : undefined

it('names the version its native build declares', () => {
  const manifest = readFileSync(fileURLToPath(new URL('../../native/Cargo.toml', import.meta.url)), 'utf8')
  expect(manifest).toContain(`version = "${GRAPH_QUERY_NATIVE_VERSION}"`)
})

it('refuses a module that is not the native build', () => {
  expect(() => loadGraphQueryNative(fileURLToPath(new URL('../../package.json', import.meta.url)))).toThrow(
    'is no rich-sbom native build',
  )
})

function set(value: GraphSubjectSet): unknown {
  return {
    kind: value.kind,
    complemented: value.complemented,
    cells: [...value.cells.values()].map(cell => [cell.a, cell.b, cell.mode, [...cell.list]]),
  }
}

// The TypeScript engine's answer in the shape the native build writes.
function shaped(value: GraphQueryValue): unknown {
  switch (value.sort) {
    case 'nodes': {
      const { universe, ...rest } = value
      return universe ? { ...rest, universe: { key: universe.key, kind: universe.kind } } : rest
    }
    case 'subjects':
      return { sort: 'subjects', set: set(value.set) }
    case 'occurrences': {
      const { occurrences } = value
      return {
        sort: 'occurrences',
        occurrences: { ...occurrences, reached: set(occurrences.reached), crossed: set(occurrences.crossed) },
      }
    }
    case 'subgraphs':
      return {
        sort: 'subgraphs',
        subgraphs: value.subgraphs.map(graph => ({ ...graph, edges: [...graph.edges] })),
      }
    case 'intos':
      return {
        sort: 'intos',
        intos: value.intos.map(answer => ({ ...answer, unresolved: [...answer.unresolved] })),
      }
    default:
      return value
  }
}

function compared(result: GraphQueryResult): unknown {
  return {
    ...(result.ok ? { value: shaped(result.value) } : { error: result.error }),
    problems: result.problems,
    steps: result.stats.steps,
    held: result.stats.held,
  }
}

function comparedNative(result: NativeQueryResult): unknown {
  return {
    ...(result.ok ? { value: result.value } : { error: result.error }),
    problems: result.problems,
    steps: result.stats.steps,
    held: result.stats.held,
  }
}

const uses = Q.subjects('group').under('use')
const tests = Q.subjects('group', 'name', 'test').under('use')
const ends = uses.except(tests).ends()
const packages = (subjects: typeof uses) => subjects.ends().follow('subject', 'package')
const dependencies = Q.nodes('dependency')
const graphs = Q.subgraph('group', Q.subjects('group'), dependencies)

const queries: QueryExpr<GraphQuerySort>[] = [
  ends,
  ends.follow('subject', 'package'),
  packages(tests).except(packages(uses.except(tests))),
  Q.subjects('memberDependency').ends(),
  Q.subjects('producerPackage').ends(),
  Q.subjects('use').up('group'),
  Q.subjects('memberDependency').up('member'),
  Q.subjects('member').under('memberDependency'),
  Q.subjects('workspace').except(Q.subjects('workspace')).under('use'),
  Q.subjects('use').ends().listers('dependsOn', 'dependency'),
  Q.occurrences('use', dependencies),
  Q.occurrences('use', dependencies).direct(),
  Q.occurrences('use', dependencies).reaching(),
  Q.steps('group', dependencies, 2),
  Q.reverseSteps('group', dependencies),
  Q.rewrites('group', dependencies),
  graphs,
  graphs.shortest(),
  graphs.count(),
  graphs.paths(5),
  graphs.allPaths(),
  Q.into('group', dependencies),
  Q.into('group', dependencies, 'matching'),
  Q.chains('group', Q.nodes('package'), 3),
  Q.chains('group', Q.nodes('package'), 2, { total: true }),
  Q.chains('group', Q.nodes('package'), 4, { together: true, entry: 'matching' }),
  Q.let('all', Q.subjects('use'), all => all.except(all.except(tests)).ends()),
]

describe.skipIf(!native)('the native engine against the TypeScript one', () => {
  it.each(Array.from({ length: 40 }, (_, seed) => seed + 1))('answers alike in the same steps, seed %i', async seed => {
    if (!native) {
      return
    }
    const doc = randomModules(seed, seed % 4 === 0 ? 6 : 1)
    const text = new TextEncoder().encode(JSON.stringify(doc))
    const expected = new GraphQueryEngine(RICH_SBOM_SPEC, graphQueryRecords(RICH_SBOM_SPEC, doc))
    const found = new GraphQueryNativeEngine(native, RICH_SBOM_SPEC, text)
    for (const query of queries) {
      const reference = await expected.run(expected.compile(query))
      const answer = await found.run(found.compile(query))
      expect(comparedNative(answer), JSON.stringify(query.node)).toEqual(compared(reference))
    }
  })

  it.each([3, 8, 12])('stops alike at each limit, seed %i', async seed => {
    if (!native) {
      return
    }
    const doc = randomModules(seed, 3)
    const text = new TextEncoder().encode(JSON.stringify(doc))
    for (const query of queries) {
      const fresh = new GraphQueryEngine(RICH_SBOM_SPEC, graphQueryRecords(RICH_SBOM_SPEC, doc))
      const { stats } = await fresh.run(fresh.compile(query))
      for (const limits of [
        { budget: stats.steps - 1 },
        { memoryLimit: stats.held - 1 },
        { budget: Infinity },
        { timeLimitMs: 0 },
      ]) {
        const expected = new GraphQueryEngine(RICH_SBOM_SPEC, graphQueryRecords(RICH_SBOM_SPEC, doc))
        const found = new GraphQueryNativeEngine(native, RICH_SBOM_SPEC, text)
        const reference = await expected.run(expected.compile(query), limits)
        const answer = await found.run(found.compile(query), limits)
        expect(comparedNative(answer), JSON.stringify(query.node)).toEqual(compared(reference))
      }
    }
  })
})
