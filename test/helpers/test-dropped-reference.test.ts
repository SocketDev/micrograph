import { describe, expect, it } from 'vitest'

import { dominatedStates } from './test-dropped-reference.js'
import { dependenciesOf } from './test-domain.js'
import { type ReferenceReading, referencePaths } from './test-paths-reference.js'
import { randomModules } from './test-utils.js'
import { groupWalk } from './test-walk-reference.js'

// The General Step Lengauer and Tarjan recount (§1): what a search from the roots that avoids the removed states does not reach.
function unreachedWithout(reading: ReferenceReading, isRemoved: (node: number) => boolean): Set<number> {
  const removed = (state: number) => isRemoved(reading.states[state]?.[1] ?? -1)
  const next = new Map<number, number[]>()
  for (const [from, to] of reading.edges) {
    next.set(from, [...(next.get(from) ?? []), to])
  }
  const kept = new Set(reading.roots.filter(root => !removed(root)))
  const walking = [...kept]
  for (let state = walking.pop(); state !== undefined; state = walking.pop()) {
    for (const to of next.get(state) ?? []) {
      if (!removed(to) && !kept.has(to)) {
        kept.add(to)
        walking.push(to)
      }
    }
  }
  return new Set(reading.states.flatMap((_, state) => (removed(state) || kept.has(state) ? [] : [state])))
}

describe('dominated states', () => {
  it.each(Array.from({ length: 30 }, (_, at) => at + 1))('are what a search avoiding the removed misses, modules %i', seed => {
    const doc = randomModules(seed, 2)
    const groups = groupWalk(doc)
    const members = doc.flatMap((record, at) => (typeof record === 'object' && record !== null && 'dependencyGroups' in record ? [at] : []))
    const removable = [...dependenciesOf(doc).values()]
    for (const cross of [undefined, 'all', 'matching'] as const) {
      for (const removed of [...removable, removable.flat()]) {
        const isRemoved = (node: number) => removed.includes(node)
        const paths = referencePaths(groups, [...groups.sources, ...members], removed, cross, () => false)
        for (const sources of [...groups.sources.map(group => [group]), ...members.map(member => [member]), members]) {
          const reading = paths.reading(sources)
          expect(dominatedStates(reading, isRemoved), `${cross} ${removed} ${sources}`).toEqual(unreachedWithout(reading, isRemoved))
        }
      }
    }
  })
})
