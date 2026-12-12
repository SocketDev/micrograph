import { describe, expect, it } from 'vitest'

import { MICRO_SBOM_SPEC } from '../../src/format/document.js'
import { Q } from '../../src/query/graph-query.js'
import { ATLAS, atlas } from '../helpers/test-atlas-docs.js'
import { dependenciesOf, exampleDoc, microSBOMSpecWithout } from '../helpers/test-domain.js'
import { workspaceSubjects } from '../helpers/test-export-reference.js'
import { queryEngine, refusal, valueOf } from '../helpers/test-query.js'
import { randomModules } from '../helpers/test-utils.js'
import { referencePaths } from '../helpers/test-paths-reference.js'
import {
  type ReferenceWalk,
  fieldsAt,
  groupWalk,
  numbers,
  unreachedWalk,
  withUnresolved,
} from '../helpers/test-walk-reference.js'

describe('variants', () => {
  it('gives §10 the package one workspace reads two ways', async () => {
    const engine = queryEngine(MICRO_SBOM_SPEC, exampleDoc())
    const expected = [{ workspace: [19, 18], package: 2, dependencies: [6, 10] }]
    expect((await valueOf(engine, Q.variants(), 'variants')).value.listings).toEqual(expected)
    const named = Q.variants(Q.subjects('workspace'))
    expect((await valueOf(engine, named, 'variants')).value.listings).toEqual(expected)
  })

  it('refuses a spec with no domain, workspaces of another kind and a domain without workspace or reads', () => {
    const engine = queryEngine(MICRO_SBOM_SPEC, exampleDoc())
    expect(refusal(() => queryEngine(ATLAS, atlas()).compile(Q.variants()))).toBe('spec')
    expect(refusal(() => engine.compile(Q.variants(Q.subjects('member'))))).toBe('sort')
    for (const field of ['workspace', 'reads'] as const) {
      expect(refusal(() => queryEngine(microSBOMSpecWithout(field), exampleDoc()).compile(Q.variants()))).toBe('spec')
    }
  })
})

// A second workspace of every other member, and a second producer of the first workspace only, so that
// §8 order ([p, w], [p, w′], [p′, w]) is not the order of the subjects' anchors, w before w′.
function twoWorkspaces(seed: number): unknown[] {
  const modules = withUnresolved(randomModules(seed))
  const workspace = modules.findIndex((_, at) => fieldsAt(modules, at)['type'] === 'workspace')
  const producer = modules.findIndex((_, at) => fieldsAt(modules, at)['type'] === 'producer')
  const members = numbers(fieldsAt(modules, workspace)['members'])
  const kept = members.filter((_, at) => at % 2 === 0)
  const second = { type: 'workspace', root: kept[0], members: kept }
  const listing = { ...fieldsAt(modules, producer), workspaces: [workspace, workspace + 1] }
  const other = { type: 'producer', tool: 'u', workspaces: [workspace] }
  return [...modules.slice(0, workspace + 1), second, listing, other]
}

// RS §8: a reading, uncrossed, from a source's roots.
function reading(walk: ReferenceWalk, source: number): Set<number> {
  const seen = new Set<number>()
  const stack = [...walk.roots(source)]
  for (let node = stack.pop(); node !== undefined; node = stack.pop()) {
    if (!seen.has(node)) {
      seen.add(node)
      stack.push(...walk.steps(source, node))
    }
  }
  return seen
}

describe('variants, against brute force', () => {
  const seeds = Array.from({ length: 20 }, (_, at) => at + 1)

  it.each(seeds)('groups each workspace subject’s reads by the package they name, modules %i', async seed => {
    const doc = twoWorkspaces(seed)
    const engine = queryEngine(MICRO_SBOM_SPEC, doc)
    const groups = groupWalk(doc)
    const workspaces = unreachedWalk(doc)
    const groupsOf = (w: number) => numbers(fieldsAt(doc, w)['members']).flatMap(m => numbers(fieldsAt(doc, m)['dependencyGroups']))
    const named = [...dependenciesOf(doc)].sort(([a], [b]) => a - b)
    const expectedOf = (chosen: readonly [number, number][]) =>
      chosen.flatMap(([p, w]) => {
        const reads = new Set([...groupsOf(w).flatMap(g => [...reading(groups, g)]), ...reading(workspaces, w)])
        return named
          .map(([pkg, dependencies]) => ({ workspace: [p, w], package: pkg, dependencies: dependencies.filter(d => reads.has(d)) }))
          .filter(each => each.dependencies.length > 1)
      })
    const all = workspaceSubjects(doc)
    const [p, w] = all[0] ?? []
    expect(p).toBeDefined()
    const isUnresolved = (node: number) => fieldsAt(doc, node)['unresolved'] === true
    const caveat = referencePaths(groups, groups.sources, [], undefined, isUnresolved).caveat([
      ...new Set(all.flatMap(([, each]) => groupsOf(each))),
    ])
    const found = await valueOf(engine, Q.variants(), 'variants')
    expect(found.value.listings).toEqual(expectedOf(all))
    expect(found.caveat).toEqual(caveat)

    const lone = numbers(fieldsAt(doc, w ?? -1)['members']).find((_, at) => at % 2 === 1)
    const first = Q.subjects('member', 'key', String(fieldsAt(doc, lone ?? -1)['key'])).up('workspace')
    const chosen = all.filter(([, each]) => each === w)
    expect((await valueOf(engine, Q.variants(first), 'variants')).value.listings).toEqual(expectedOf(chosen))
    const rest = Q.subjects('workspace').except(first)
    const others = all.filter(([, each]) => each !== w)
    expect((await valueOf(engine, Q.variants(rest), 'variants')).value.listings).toEqual(expectedOf(others))
  })
})
