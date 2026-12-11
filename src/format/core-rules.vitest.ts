import { describe, it } from 'vitest'

import { microSBOMW3bBreaks } from './core-rules.js'
import { isObject } from './document.js'
import { microSBOMInputAccess, microSBOMNodeOf } from '../store/store.js'
import { below as within, random } from '../testing/test-scenarios.js'

function randomRecords(seed: number): unknown[] {
  const next = random(Math.imul(seed, 0x9e3779b1))
  const below = (n: number) => within(next, n)
  // A long chain of levels, each on a module dependency of its own, outgrows
  // what is kept below each dependency.
  const levels = seed % 4 ? 0 : 400
  const dependencies = 2 * levels + 1 + below(200)
  const replacements = below(10)
  const members = levels + 1 + below(100)
  const groups = below(2 * members)
  const firstGroup = dependencies + replacements
  const firstMember = firstGroup + groups
  const pick = (most: number, from: number, n: number) =>
    n ? Array.from({ length: below(most + 1) }, () => from + below(n)) : []
  const records: unknown[] = []
  for (let level = 0; level < levels; level++) {
    const next = level + 1 < levels ? [2 * level + 3] : []
    records.push(
      { type: 'dependency', member: firstMember + level },
      { type: 'dependency', package: 0, dependsOn: [2 * level, ...next] },
    )
  }
  for (let at = 2 * levels; at < dependencies; at++) {
    const dependsOn = pick(4, 0, dependencies)
    records.push(
      below(2) === 0
        ? {
            type: 'dependency',
            member: firstMember + below(members),
            dependsOn,
          }
        : { type: 'dependency', package: 0, dependsOn },
    )
  }
  for (let at = 0; at < replacements; at++) {
    records.push({
      type: 'replacement',
      from: below(dependencies),
      to: below(dependencies),
    })
  }
  for (let at = 0; at < groups; at++) {
    records.push({
      type: 'dependencyGroup',
      name: String(at),
      direct: [...(levels && at === 0 ? [1] : []), ...pick(2, 0, dependencies)],
      replacements: pick(1, dependencies, replacements),
    })
  }
  for (let at = 0; at < members; at++) {
    records.push({
      type: 'member',
      key: String(at),
      dependencyGroups: pick(2, firstGroup, groups),
    })
  }
  for (let workspace = 1 + below(6); workspace > 0; workspace--) {
    const listed = [firstMember, ...pick(members, firstMember, members)]
    records.push({
      type: 'workspace',
      root: firstMember,
      members: [...new Set(listed)],
      unreached: pick(1, 0, dependencies),
    })
  }
  return records
}

function listOf(record: unknown, name: string): number[] {
  const value = isObject(record) ? record[name] : undefined
  if (typeof value === 'number') {
    return [value]
  }
  return Array.isArray(value)
    ? value.filter(entry => typeof entry === 'number')
    : []
}

function walkedBreaks(records: readonly unknown[]): string[] {
  const breaks: string[] = []
  for (const [workspace, record] of records.entries()) {
    if (!isObject(record) || record['type'] !== 'workspace') {
      continue
    }
    const listed = new Set(listOf(record, 'members'))
    const walk = listOf(record, 'unreached')
    for (const member of listed) {
      for (const group of listOf(records[member], 'dependencyGroups')) {
        walk.push(...listOf(records[group], 'direct'))
        for (const replacement of listOf(records[group], 'replacements')) {
          walk.push(...listOf(records[replacement], 'to'))
        }
      }
    }
    const seen = new Set<number>()
    const missing = new Set<number>()
    while (walk.length) {
      const dependency = walk.pop() ?? 0
      if (seen.has(dependency)) {
        continue
      }
      seen.add(dependency)
      for (const member of listOf(records[dependency], 'member')) {
        if (!listed.has(member)) {
          missing.add(member)
        }
      }
      walk.push(...listOf(records[dependency], 'dependsOn'))
    }
    for (const member of [...missing].sort((a, b) => a - b)) {
      breaks.push(`${workspace} ${member}`)
    }
  }
  return breaks
}

describe('microSBOMW3bBreaks', () => {
  it.for(Array.from({ length: 400 }, (_, seed) => seed + 1))(
    'finds what a walk from each workspace finds, seed %i',
    async (seed, { expect }) => {
      const records = randomRecords(seed)
      const inputs = records.map((record, at) => microSBOMNodeOf(record, at))
      const { access } = microSBOMInputAccess(inputs)
      const ofType = (type: string) =>
        records.flatMap((record, at) =>
          isObject(record) && record['type'] === type ? [at] : [],
        )
      const dependencies = ofType('dependency')
      const workspaces = ofType('workspace')
      const breaks = await microSBOMW3bBreaks(
        access,
        records.length,
        dependencies,
        workspaces,
      )
      expect(
        breaks.map(({ workspace, member }) => `${workspace} ${member}`),
      ).toEqual(walkedBreaks(records))
      const limited = await microSBOMW3bBreaks(
        access,
        records.length,
        dependencies,
        workspaces,
        1,
      )
      expect(limited).toHaveLength(Math.min(1, breaks.length))
      expect(breaks).toEqual(expect.arrayContaining(limited))
    },
  )
})
