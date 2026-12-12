import { isObject } from '../../src/format/document.js'
import { below as within, random } from './test-scenarios.js'

/**
 * Random MicroSBOM records as a record list, a package first, whose module
 * dependencies name members their workspaces may not list (W3b).
 */
export function randomWithinRecords(seed: number): Record<string, unknown>[] {
  const next = random(Math.imul(seed, 0x9e3779b1))
  const below = (n: number) => within(next, n)
  // A long chain of levels, each on a module dependency of its own, outgrows
  // what is kept below each dependency.
  const levels = seed % 4 ? 0 : 400
  const firstDependency = 1
  const dependencies = 2 * levels + 1 + below(200)
  const replacements = below(10)
  const members = levels + 1 + below(100)
  const groups = below(2 * members)
  const firstReplacement = firstDependency + dependencies
  const firstGroup = firstReplacement + replacements
  const firstMember = firstGroup + groups
  const pick = (most: number, from: number, n: number) =>
    n ? Array.from({ length: below(most + 1) }, () => from + below(n)) : []
  const records: Record<string, unknown>[] = [{ type: 'package', id: 'p@1' }]
  for (let level = 0; level < levels; level++) {
    const next = level + 1 < levels ? [firstDependency + 2 * level + 3] : []
    records.push(
      { type: 'dependency', member: firstMember + level },
      { type: 'dependency', package: 0, dependsOn: [firstDependency + 2 * level, ...next] },
    )
  }
  for (let at = 2 * levels; at < dependencies; at++) {
    const dependsOn = pick(4, firstDependency, dependencies)
    records.push(
      below(2) === 0
        ? { type: 'dependency', member: firstMember + below(members), dependsOn }
        : { type: 'dependency', package: 0, dependsOn },
    )
  }
  for (let at = 0; at < replacements; at++) {
    records.push({
      type: 'replacement',
      from: firstDependency + below(dependencies),
      to: firstDependency + below(dependencies),
    })
  }
  for (let at = 0; at < groups; at++) {
    records.push({
      type: 'dependencyGroup',
      name: String(at),
      direct: [...(levels && at === 0 ? [firstDependency + 1] : []), ...pick(2, firstDependency, dependencies)],
      replacements: pick(1, firstReplacement, replacements),
    })
  }
  for (let at = 0; at < members; at++) {
    records.push({ type: 'member', key: String(at), dependencyGroups: pick(2, firstGroup, groups) })
  }
  for (let workspace = 1 + below(6); workspace > 0; workspace--) {
    const listed = [firstMember, ...pick(members, firstMember, members)]
    records.push({
      type: 'workspace',
      root: firstMember,
      members: [...new Set(listed)],
      unreached: pick(1, firstDependency, dependencies),
    })
  }
  return records
}

function listOf(record: unknown, name: string): number[] {
  const value = isObject(record) ? record[name] : undefined
  if (typeof value === 'number') {
    return [value]
  }
  return Array.isArray(value) ? value.filter(entry => typeof entry === 'number') : []
}

/** Each workspace and member W3b breaks, by list position, as a walk from the workspace finds them. */
export function walkedWithinBreaks(records: readonly unknown[]): [number, number][] {
  const breaks: [number, number][] = []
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
    for (let dependency = walk.pop(); dependency !== undefined; dependency = walk.pop()) {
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
      breaks.push([workspace, member])
    }
  }
  return breaks
}
