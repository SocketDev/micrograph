import { describe, expect, it } from 'vitest'
import { RankableEdges, rankInOrder } from '../../src/util/refine-in-order.js'

function chains(count: number, length: number) {
  const edges = new RankableEdges()
  for (let chain = 0; chain < count; chain++) {
    for (let at = 0; at < length; at++) {
      const node = chain * length + at
      edges.list(false, at + 1 < length ? [node + 1] : [])
      edges.endNode()
    }
  }
  return {
    size: count * length,
    ...edges.arrays(),
    compareFirst: () => 0,
  }
}

describe('rankInOrder', () => {
  it('ranks a long chain of alike labels, shortest tail first', async () => {
    const length = 200_000
    const rank = await rankInOrder(chains(1, length))
    for (let at = 0; at < length; at += 997) {
      expect(rank[at]).toBe(length - 1 - at)
    }
  })

  it('gives alike nodes one rank', async () => {
    const rank = await rankInOrder(chains(2, 3))
    expect(Array.from(rank)).toEqual([4, 2, 0, 4, 2, 0])
  })

  it('splits by ordered edges in order and set edges sorted', async () => {
    const edges = new RankableEdges()
    const lists: [boolean, number[]][] = [
      [true, []],
      [true, [~1]],
      [true, [~0]],
      [true, [1, 2]],
      [true, [2, 1]],
      [false, [2, 1]],
    ]
    for (const [ordered, targets] of lists) {
      edges.list(ordered, targets)
      edges.endNode()
    }
    const rank = await rankInOrder({
      size: lists.length,
      ...edges.arrays(),
      compareFirst: () => 0,
    })
    expect(Array.from(rank)).toEqual([0, 2, 1, 5, 3, 3])
  })
})
