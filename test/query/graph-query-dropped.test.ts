import { describe, expect, it } from 'vitest'

import { MICRO_SBOM_SPEC } from '../../src/format/document.js'
import { Q } from '../../src/query/graph-query.js'
import { ATLAS, atlas } from '../helpers/test-atlas-docs.js'
import { referenceDropped } from '../helpers/test-dropped-reference.js'
import { dependenciesOf, exampleDoc } from '../helpers/test-domain.js'
import { referencePaths } from '../helpers/test-paths-reference.js'
import { queryEngine, refusal, valueOf } from '../helpers/test-query.js'
import { randomModules } from '../helpers/test-utils.js'
import { fieldsAt, groupWalk, withUnresolved } from '../helpers/test-walk-reference.js'

const GUAVA = 'pkg:maven/com.google.guava/guava@33.0.0-jre?type=jar'
const JIMFS = 'pkg:maven/com.google.jimfs/jimfs@1.3.0?type=jar'

const item = (source: number | undefined, nodes: number[], packages: number[]) => ({
  ...(source === undefined ? {} : { source }),
  nodes,
  packages,
  unresolved: [],
  incomplete: [],
})

describe('dropped', () => {
  it('gives §10 what taking a package out takes with it, per reading', async () => {
    const engine = queryEngine(MICRO_SBOM_SPEC, exampleDoc())
    const of = async (id: string, options: Parameters<typeof Q.dropped>[1]) =>
      (await valueOf(engine, Q.dropped(Q.nodes('package', 'id', id), options), 'dropped')).value.listings
    expect(await of(GUAVA, { cross: 'all', bySource: true })).toEqual([item(15, [5], [1]), item(16, [5, 9], [0, 1])])
    expect(await of(JIMFS, { cross: 'all', bySource: true })).toEqual([item(16, [9, 10], [0])])
    expect(await of(JIMFS, { bySource: true })).toEqual([item(16, [9, 10], [0, 2])])
    expect(await of(GUAVA, { cross: 'all' })).toEqual([item(undefined, [5, 9], [0, 1])])
  })

  it('refuses a spec with no domain, packages of another kind and sources of another kind', () => {
    const engine = queryEngine(MICRO_SBOM_SPEC, exampleDoc())
    expect(refusal(() => engine.compile(Q.dropped(Q.nodes('package'), { cross: 'matching', bySource: true })))).toBeUndefined()
    expect(refusal(() => queryEngine(ATLAS, atlas()).compile(Q.dropped(Q.nodes('place'))))).toBe('spec')
    expect(refusal(() => engine.compile(Q.dropped(Q.nodes('member'))))).toBe('sort')
    expect(refusal(() => engine.compile(Q.dropped(Q.nodes('package'), { sources: Q.nodes('dependency') })))).toBe('sort')
  })
})

describe('dropped, against brute force', () => {
  const seeds = Array.from({ length: 20 }, (_, at) => at + 1)

  it.each(seeds)('finds what the removed dependencies dominate, modules %i', async seed => {
    const doc = withUnresolved(randomModules(seed, 2))
    const engine = queryEngine(MICRO_SBOM_SPEC, doc)
    const isUnresolved = (node: number) => fieldsAt(doc, node)['unresolved'] === true
    const isIncomplete = (node: number) => fieldsAt(doc, node)['incomplete'] === true
    const groups = groupWalk(doc)
    const members = doc.flatMap((_, at) => (fieldsAt(doc, at)['type'] === 'member' ? [at] : []))
    const packagesOf = (node: number) => {
      const pkg = fieldsAt(doc, node)['package']
      return typeof pkg === 'number' ? [pkg] : []
    }
    const byPackage = dependenciesOf(doc)
    const choices = [...[...byPackage.keys()].map(pkg => [pkg]), [...byPackage.keys()]]
    for (const chosen of choices) {
      const removed = new Set(chosen.flatMap(pkg => byPackage.get(pkg) ?? []))
      const ids = chosen.map(pkg => String(fieldsAt(doc, pkg)['id']))
      for (const cross of [undefined, 'all', 'matching'] as const) {
        const paths = referencePaths(groups, members, [...removed], cross, isUnresolved)
        for (const bySource of [false, true]) {
          const expected = (bySource ? members.map(member => [member]) : [members]).flatMap(sources => {
            const found = referenceDropped(paths.reading(sources), node => removed.has(node), packagesOf, chosen)
            const caveat = paths.caveat(sources)
            return found
              ? [
                  {
                    ...(bySource ? { source: sources[0] } : {}),
                    ...found,
                    unresolved: caveat.filter(node => !isIncomplete(node)),
                    incomplete: caveat.filter(isIncomplete),
                  },
                ]
              : []
          })
          const query = Q.dropped(Q.named('package', 'id', Q.param('ids')), { ...(cross ? { cross } : {}), bySource })
          const found = await valueOf(engine, query, 'dropped', { params: { ids } })
          expect(found.value.listings, `${chosen} ${cross} ${bySource}`).toEqual(expected)
          expect(found.caveat).toEqual(paths.caveat(members))
        }
        const dependencies = await valueOf(
          engine,
          Q.dependencies(Q.named('package', 'id', Q.param('ids')), undefined, cross),
          'nodes',
          { params: { ids } },
        )
        const together = await valueOf(engine, Q.dropped(Q.named('package', 'id', Q.param('ids')), cross ? { cross } : {}), 'dropped', {
          params: { ids },
        })
        for (const { packages } of together.value.listings) {
          expect(packages.every(pkg => dependencies.value.nodes.includes(pkg))).toBe(true)
        }
      }
    }
  })
})
