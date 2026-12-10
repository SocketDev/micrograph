import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

import { describe, expect, it } from 'vitest'

import { RICH_SBOM_HEADER, RICH_SBOM_SPEC } from '../format/document.js'
import { below, random } from '../testing/test-scenarios.js'
import { answered, modelOf, randomModules, withoutUniverse } from '../testing/test-utils.js'
import { sortedUniq } from '../util/arrays.js'
import {
  GraphQueryModel,
  GraphQueryWork,
  MANY,
  graphQueryRecords,
} from './graph-query-model.js'
import {
  GRAPH_QUERY_NATIVE_VERSION,
  loadGraphQueryNative,
} from './graph-query-native.js'
import { GraphQueryEngine, Q } from './graph-query.js'

import type { GraphQueryNative } from './graph-query-native.js'

const path = process.env['RICH_SBOM_NATIVE']
const native = path ? loadGraphQueryNative(path) : undefined

// A chain whose every link also depends on a dependency one group replaces,
// so the replaced ones met below a link outgrow what a model lists per link.
function replacedChain(length: number): unknown[] {
  const doc: unknown[] = [RICH_SBOM_HEADER, { type: 'package', id: 'p@1' }]
  const links = doc.length
  const leaves = links + length
  const replacements = leaves + length
  for (let at = 0; at < length; at++) {
    const dependsOn = at + 1 < length ? [links + at + 1, leaves + at] : [leaves + at]
    doc.push({ type: 'dependency', package: 1, dependsOn })
  }
  for (let at = 0; at < length; at++) {
    doc.push({ type: 'dependency', package: 1 })
  }
  for (let at = 0; at < length; at++) {
    doc.push({ type: 'replacement', from: leaves + at, to: links + ((at * 7) % length) })
  }
  const groups = doc.length
  const replaced = Array.from({ length }, (_, at) => replacements + at)
  doc.push({ type: 'dependencyGroup', name: 'main', direct: [links], replacements: replaced })
  doc.push({ type: 'dependencyGroup', name: 'test', direct: [links + 1] })
  const member = doc.push({ type: 'member', key: 'm', dependencyGroups: [groups, groups + 1] }) - 1
  const workspace = doc.push({ type: 'workspace', root: member, members: [member] }) - 1
  doc.push({ type: 'producer', tool: 't', workspaces: [workspace] })
  return doc
}

function targetSets(model: GraphQueryModel, seed: number): number[][] {
  const next = random(seed)
  const nodes = model.positionsOf(model.walk.node)
  const crossings = nodes.filter(node => model.crossing[node])
  const picked = (count: number) =>
    sortedUniq(Array.from({ length: count }, () => nodes[below(next, nodes.length)] ?? 0))
  return [
    ...[1, 2, 3].map(pkg => model.naming([pkg])),
    crossings,
    nodes,
    picked(1),
    picked(Math.ceil(nodes.length / 4)),
  ]
}

async function hitsOf(model: GraphQueryModel, targets: readonly number[], limit = Infinity) {
  const work = new GraphQueryWork('test', limit)
  try {
    return { hits: [...(await model.identityHits(targets, work))], spent: work.spent }
  } catch (error) {
    return { error: String(error), spent: work.spent }
  }
}

describe('the native addon', () => {
  it('is the version the crate declares', () => {
    const manifest = readFileSync(new URL('../../native/Cargo.toml', import.meta.url), 'utf8')
    expect(/^version = "([^"]+)"$/m.exec(manifest)?.[1]).toBe(GRAPH_QUERY_NATIVE_VERSION)
  })

  it('refuses a module that is not the addon', () => {
    const notAddon = fileURLToPath(new URL('../../package.json', import.meta.url))
    expect(() => loadGraphQueryNative(notAddon)).toThrow('is not a graph query addon')
  })
})

describe.skipIf(!native)('walk identity hits, native against TypeScript', () => {
  const cases = [
    ...Array.from({ length: 150 }, (_, seed) => [seed + 1, 1]),
    ...Array.from({ length: 20 }, (_, seed) => [seed + 1, 20]),
  ]

  it.each(cases)('reach the same targets in the same steps, seed %i scale %i', async (seed, scale) => {
    const doc = randomModules(seed, scale)
    const plain = await modelOf(RICH_SBOM_SPEC, 'group', doc)
    const fast = await modelOf(RICH_SBOM_SPEC, 'group', doc, native)
    for (const targets of targetSets(plain, seed)) {
      const expected = await hitsOf(plain, targets)
      expect(await hitsOf(fast, targets)).toEqual(expected)
      if (expected.spent > 0) {
        const short = await hitsOf(plain, targets, expected.spent - 1)
        expect(short.error).toContain('needs more than')
        expect(await hitsOf(fast, targets, expected.spent - 1)).toEqual(short)
      }
    }
  })

  it.each([10, 200])('reach alike past the replaced ones a model lists per link, chain of %i', async length => {
    const doc = replacedChain(length)
    const plain = await modelOf(RICH_SBOM_SPEC, 'group', doc)
    const fast = await modelOf(RICH_SBOM_SPEC, 'group', doc, native)
    expect(plain.frontiers.includes(MANY)).toBe(length > 10)
    for (const targets of targetSets(plain, length)) {
      expect(await hitsOf(fast, targets)).toEqual(await hitsOf(plain, targets))
    }
  })

  it('stops on the time limit at the step the run’s own clock reads it', async () => {
    const doc = randomModules(1, 200)
    const stopped = async (model: GraphQueryModel) => {
      const work = new GraphQueryWork('test', Infinity, 0)
      work.step(1000)
      const after = performance.now() + 1
      while (performance.now() < after) {
        continue
      }
      await expect(model.identityHits(model.positionsOf(model.walk.node), work)).rejects.toThrow(
        'takes more than 0 ms',
      )
      return work.spent
    }
    const fast = await stopped(await modelOf(RICH_SBOM_SPEC, 'group', doc, native))
    expect(fast).toBe(await stopped(await modelOf(RICH_SBOM_SPEC, 'group', doc)))
  })

  it('charges the arrays it copies to the run loading the model', async () => {
    const doc = randomModules(3, 4)
    const plain = await modelOf(RICH_SBOM_SPEC, 'group', doc)
    const fast = await modelOf(RICH_SBOM_SPEC, 'group', doc, native)
    expect(fast.held).toBeGreaterThan(plain.held + plain.step.targets.length)
  })
})

describe.skipIf(!native)('queries, native against TypeScript', () => {
  const uses = Q.subjects('group').under('use')
  const tests = Q.subjects('group', 'name', 'test').under('use')
  const ends = uses.except(tests).ends()
  const packages = (set: typeof uses) => set.ends().follow('subject', 'package')
  const queries = [
    ends,
    ends.follow('subject', 'package'),
    packages(tests).except(packages(uses.except(tests))),
    Q.subjects('memberDependency').ends(),
    Q.subjects('producerPackage').ends(),
  ]

  it.each(Array.from({ length: 40 }, (_, seed) => seed + 1))('answer alike in the same steps, seed %i', async seed => {
    const doc = randomModules(seed, seed % 4 === 0 ? 10 : 1)
    const records = graphQueryRecords(RICH_SBOM_SPEC, doc)
    const plain = new GraphQueryEngine(RICH_SBOM_SPEC, records)
    const fast = new GraphQueryEngine(RICH_SBOM_SPEC, records, native ? { native } : {})
    for (const query of queries) {
      const expected = await plain.run(plain.compile(query))
      const found = await fast.run(fast.compile(query))
      const { value, caveat } = answered(found)
      const reference = answered(expected)
      expect(withoutUniverse(value)).toEqual(withoutUniverse(reference.value))
      expect(caveat).toEqual(reference.caveat)
      expect(found.stats.steps).toBe(expected.stats.steps)
    }
  })
})
