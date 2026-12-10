import { describe, expect, it } from 'vitest'

import { LockfileWorkspace } from './lockfile-encoding.js'

import type {
  LockfileEncoding,
  LockfileGraph,
  LockfileOrder,
} from './lockfile-encoding.js'

const VARIANTS = 4

// A content is a package or member and a variant of its facts.
const ORDER: LockfileOrder = {
  labelOf: content => Math.floor(content / VARIANTS),
  compareLabels: (a, b) => a - b,
  compareContents: (a, b) => a - b,
}

type Member = {
  contents: number[]
  children: number[][]
  groups: number[][]
  declarations?: number[]
}

function graphOf({ contents, children }: Member): LockfileGraph {
  const childStart = [0]
  for (const list of children) {
    childStart.push((childStart.at(-1) ?? 0) + list.length)
  }
  return {
    contents: Int32Array.from(contents),
    childStart: Int32Array.from(childStart),
    children: Int32Array.from(children.flat()),
  }
}

async function encode(members: readonly Member[]) {
  const workspace = new LockfileWorkspace(ORDER)
  const added = []
  for (const member of members) {
    added.push(
      await workspace.addMember(
        graphOf(member),
        member.groups,
        member.declarations,
      ),
    )
  }
  return { encoding: await workspace.finish(), added }
}

function readsAs(
  encoding: LockfileEncoding,
  member: Member,
  pairs: [number, number][],
  replacements: readonly [number, number][],
): Map<number, Set<number>> | undefined {
  const to = new Map(replacements)
  const labelOf = (dependency: number) =>
    ORDER.labelOf(encoding.contents[dependency] ?? -1)
  const seen = new Set<string>()
  const read = new Map<number, Set<number>>()
  const pending = [...pairs]
  for (let pair = pending.pop(); pair; pair = pending.pop()) {
    const [position, dependency] = pair
    if (seen.has(`${position},${dependency}`)) {
      continue
    }
    seen.add(`${position},${dependency}`)
    read.set(position, (read.get(position) ?? new Set()).add(dependency))
    if (encoding.contents[dependency] !== member.contents[position]) {
      return undefined
    }
    const targets = new Map<number, number>()
    for (const target of encoding.dependsOn[dependency] ?? []) {
      const replaced = to.get(target) ?? target
      if (targets.has(labelOf(replaced))) {
        return undefined
      }
      targets.set(labelOf(replaced), replaced)
    }
    const children = member.children[position] ?? []
    if (targets.size !== children.length) {
      return undefined
    }
    for (const child of children) {
      const target = targets.get(ORDER.labelOf(member.contents[child] ?? -1))
      if (target === undefined) {
        return undefined
      }
      pending.push([child, target])
    }
  }
  return read
}

async function expectFaithful(members: readonly Member[]) {
  const { encoding, added } = await encode(members)
  const nodes = Array.from(encoding.contents, (content, dependency) =>
    [content, ...(encoding.dependsOn[dependency] ?? [])].join(),
  )
  expect(new Set(nodes).size).toBe(nodes.length)
  const usedTo = new Set<number>()
  for (const group of encoding.groups) {
    const froms = new Set(group.replacements.map(([from]) => from))
    expect(froms.size).toBe(group.replacements.length)
    for (const [from, to] of group.replacements) {
      expect(from).not.toBe(to)
      expect(froms.has(to)).toBe(false)
      expect(ORDER.labelOf(encoding.contents[from] ?? -1)).toBe(
        ORDER.labelOf(encoding.contents[to] ?? -2),
      )
      usedTo.add(to)
    }
  }
  const froms = new Set(
    encoding.groups.flatMap(({ replacements }) =>
      replacements.map(([from]) => from),
    ),
  )
  for (const to of usedTo) {
    expect(froms.has(to)).toBe(false)
  }
  for (const [index, member] of members.entries()) {
    const { groups, declarations } = added[index] ?? {
      groups: [],
      declarations: [],
    }
    const read = new Map<number, Set<number>>()
    const readings: {
      replacements: readonly [number, number][]
      reached: Set<number>
    }[] = []
    for (const [turn, direct] of member.groups.entries()) {
      const group = encoding.groups[groups[turn] ?? -1]
      expect(group).toBeDefined()
      const used = new Set<number>()
      const reached = new Set<number>()
      readings.push({ replacements: group?.replacements ?? [], reached })
      for (const position of direct) {
        const matches = (group?.direct ?? []).flatMap(dependency => {
          const reads = readsAs(
            encoding,
            member,
            [[position, dependency]],
            group?.replacements ?? [],
          )
          return reads ? [{ dependency, reads }] : []
        })
        expect(matches).toHaveLength(1)
        for (const { dependency, reads } of matches) {
          used.add(dependency)
          for (const [at, dependencies] of reads) {
            for (const read_ of dependencies) {
              read.set(at, (read.get(at) ?? new Set()).add(read_))
              reached.add(read_)
            }
          }
        }
      }
      expect(used.size).toBe(group?.direct.length)
    }
    for (const [at, position] of (member.declarations ?? []).entries()) {
      const dependencies = (declarations[at] ?? []).map(
        id => encoding.dependencyOf[id] ?? -1,
      )
      const fromGroups = read.get(position)
      if (fromGroups) {
        expect(new Set(dependencies)).toEqual(fromGroups)
        continue
      }
      // An alike copy a group reaches is read through that group.
      for (const dependency of dependencies) {
        const through = readings.filter(({ reached }) =>
          reached.has(dependency),
        )
        if (!through.length) {
          expect(dependencies).toHaveLength(1)
        }
        expect(
          (through.length ? through : [{ replacements: [] }]).some(
            ({ replacements }) =>
              readsAs(encoding, member, [[position, dependency]], replacements),
          ),
        ).toBe(true)
      }
    }
  }
  return encoding
}

function random(seed: number) {
  let state = seed >>> 0
  return (below: number) => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0
    return state % below
  }
}

function randomMember(
  next: (below: number) => number,
  cycles: boolean,
): Member {
  const size = 2 + next(24)
  const contents = Array.from(
    { length: size },
    () => next(6) * VARIANTS + next(2),
  )
  const children = contents.map((_, position) => {
    const labels = new Set<number>()
    const list: number[] = []
    for (let tries = next(4); tries > 0; tries--) {
      const child =
        cycles && next(5) === 0 ? next(size) : position + 1 + next(size)
      if (child >= size) {
        continue
      }
      const label = ORDER.labelOf(contents[child] ?? -1)
      if (!labels.has(label)) {
        labels.add(label)
        list.push(child)
      }
    }
    return list
  })
  const groups = Array.from({ length: next(3) }, () =>
    Array.from({ length: 1 + next(3) }, () => next(size)),
  )
  const declarations = Array.from({ length: next(4) }, () => next(size))
  return { contents, children, groups, declarations }
}

function described(
  encoding: LockfileEncoding,
  dependency: number,
  depth: number,
): string {
  const content = `${encoding.contents[dependency]}`
  if (!depth) {
    return content
  }
  const below = [...(encoding.dependsOn[dependency] ?? [])]
    .map(target => described(encoding, target, depth - 1))
    .sort()
  return `${content}(${below.join()})`
}

async function replacementsByGroup(
  members: readonly Member[],
): Promise<string[][][]> {
  const { encoding, added } = await encode(members)
  return added.map(({ groups }) =>
    groups.map(group =>
      (encoding.groups[group]?.replacements ?? [])
        .map(
          ([from, to]) =>
            `${described(encoding, from, 4)} > ${described(encoding, to, 4)}`,
        )
        .sort(),
    ),
  )
}

describe('LockfileWorkspace', () => {
  it('records a difference deep in a tree once', async () => {
    const chain = (leaf: number): Member => ({
      contents: [0, 4, 8, 12 + leaf],
      children: [[1], [2], [3], []],
      groups: [[0]],
    })
    const encoding = await expectFaithful([chain(0), chain(0), chain(1)])
    expect(encoding.contents).toHaveLength(5)
    expect(
      encoding.groups.map(({ replacements }) => replacements.length),
    ).toEqual([0, 0, 1])
  })

  it('breaks a tie by the contents that sort first', async () => {
    const chain = (leaf: number): Member => ({
      contents: [0, 4 + leaf],
      children: [[1], []],
      groups: [[0]],
    })
    const encoding = await expectFaithful([chain(1), chain(0)])
    const [first] = encoding.groups
    const [[from, to] = []] = encoding.groups[0]?.replacements ?? []
    expect(first?.replacements).toHaveLength(1)
    expect(encoding.contents[from ?? -1]).toBe(4)
    expect(encoding.contents[to ?? -1]).toBe(5)
  })

  it('points at exact dependencies where one tree reaches a package twice', async () => {
    const encoding = await expectFaithful([
      {
        contents: [0, 4, 8, 12, 13],
        children: [[1, 2], [3], [4], [], []],
        groups: [[0]],
      },
    ])
    expect(encoding.groups[0]?.replacements).toEqual([])
  })

  it('reads unreached dependencies with no replacements', async () => {
    await expectFaithful([
      {
        contents: [0, 4],
        children: [[1], []],
        groups: [[0]],
      },
      {
        contents: [0, 5, 8, 4],
        children: [[1], [], [3], []],
        groups: [[0]],
        declarations: [2, 0],
      },
    ])
  })

  // The second group writes its cycle as the declared dependency with a
  // replacement below it, so it reaches that dependency.
  it('lists no declaration a group of its member reaches', async () => {
    const { encoding, added } = await encode([
      {
        contents: [0, 4, 0, 4],
        children: [[2], [1], [], [0]],
        groups: [[0, 1]],
      },
      {
        contents: [0, 0, 0, 0, 0, 0],
        children: [[], [0], [3], [4, 4], [2, 5], [3]],
        groups: [[0, 3], [3]],
        declarations: [1],
      },
    ])
    const [declared] = added[1]?.declarations[0] ?? []
    const dependency = encoding.dependencyOf[declared ?? -1] ?? -1
    expect(encoding.groups[2]?.direct).toEqual([dependency])
    expect(encoding.unreached).not.toContain(dependency)
  })

  it('merges alike cycles', async () => {
    const cycle: Member = {
      contents: [0, 4],
      children: [[1], [0]],
      groups: [],
      declarations: [0],
    }
    const encoding = await expectFaithful([cycle, cycle])
    expect(encoding.contents).toHaveLength(2)
    expect(encoding.unreached).toHaveLength(2)
  })

  // A reads as a leaf, as A -> leaf and as A -> itself: counting encoded
  // dependencies, every choice makes another one the most reached.
  it('chooses where a package that depends on itself is reached twice', async () => {
    const encoding = await expectFaithful([
      { contents: [4, 4, 4], children: [[], [1], [0]], groups: [[2], [1]] },
    ])
    expect(encoding.contents).toHaveLength(2)
  })

  // Counting encoded dependencies, two choices are each consistent and a
  // round of choices alternates between two that are not.
  it('chooses where two packages depend on each other', async () => {
    await expectFaithful([
      { contents: [4, 0, 4], children: [[], [0], [1]], groups: [[2], [2]] },
      {
        contents: [0, 5, 0],
        children: [[], [0], [1]],
        groups: [[1], [2], [2]],
      },
    ])
  })

  it('reads a package alike whatever the order of its dependencies', async () => {
    for (const count of [3, 12, 40]) {
      const labels = Array.from({ length: count }, (_, index) => index + 1)
      const fan = (order: readonly number[]): Member => ({
        contents: [0, ...order.map(label => label * VARIANTS)],
        children: [order.map((_, index) => index + 1), ...order.map(() => [])],
        groups: [[0]],
      })
      const encoding = await expectFaithful([
        fan(labels),
        fan([...labels].reverse()),
        fan([
          ...labels.filter(label => label % 2),
          ...labels.filter(label => !(label % 2)),
        ]),
      ])
      expect(encoding.contents).toHaveLength(count + 1)
    }
  })

  it('chooses the usual dependencies whatever the member order', async () => {
    for (let seed = 1; seed <= 400; seed++) {
      const next = random(seed)
      const members = Array.from({ length: 2 + next(4) }, () =>
        randomMember(next, seed % 4 === 0),
      )
      expect(await replacementsByGroup([...members].reverse())).toEqual(
        (await replacementsByGroup(members)).reverse(),
      )
    }
  })

  it('reads every group as recorded', async () => {
    for (let seed = 1; seed <= 400; seed++) {
      const next = random(seed)
      await expectFaithful(
        Array.from({ length: 1 + next(4) }, () =>
          randomMember(next, seed % 4 === 0),
        ),
      )
    }
  })
})
