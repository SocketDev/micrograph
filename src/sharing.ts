import { shouldYieldEventLoop, yieldEventLoop } from './yield.js'

export type Adjacency = {
  readonly start: Int32Array
  readonly targets: Int32Array
}

export async function adjacencyOf(
  edges: readonly (readonly number[])[],
): Promise<Adjacency> {
  const start = new Int32Array(edges.length + 1)
  for (const [node, list] of edges.entries()) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    start[node + 1] = (start[node] ?? 0) + list.length
  }
  const targets = new Int32Array(start[edges.length] ?? 0)
  for (const [node, list] of edges.entries()) {
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
    targets.set(list, start[node] ?? 0)
  }
  return { start, targets }
}

// No recursion, as a walk can be deeper than the call stack allows. Each
// component comes after every component it reaches.
export async function forEachStronglyConnected(
  edges: readonly (readonly number[])[] | Adjacency,
  visit: (members: number[]) => void,
): Promise<void> {
  const { start, targets } =
    'targets' in edges ? edges : await adjacencyOf(edges)
  const size = start.length - 1
  const order = new Int32Array(size).fill(-1)
  const low = new Int32Array(size)
  const open = new Uint8Array(size)
  const stack: number[] = []
  const path: number[] = []
  const nextEdge: number[] = []
  let visited = 0
  const enter = (node: number) => {
    order[node] = visited
    low[node] = visited
    visited++
    stack.push(node)
    open[node] = 1
    path.push(node)
    nextEdge.push(start[node] ?? 0)
  }
  for (let root = 0; root < size; root++) {
    if (order[root] !== -1) {
      continue
    }
    enter(root)
    while (path.length) {
      if (shouldYieldEventLoop()) {
        await yieldEventLoop()
      }
      const depth = path.length - 1
      const node = path[depth] ?? 0
      const edge = nextEdge[depth] ?? 0
      if (edge < (start[node + 1] ?? 0)) {
        nextEdge[depth] = edge + 1
        const target = targets[edge] ?? 0
        if (order[target] === -1) {
          enter(target)
        } else if (open[target]) {
          low[node] = Math.min(low[node] ?? 0, order[target] ?? 0)
        }
        continue
      }
      path.pop()
      nextEdge.pop()
      const parent = path[depth - 1]
      if (parent !== undefined) {
        low[parent] = Math.min(low[parent] ?? 0, low[node] ?? 0)
      }
      if (low[node] === order[node]) {
        const members: number[] = []
        for (let member = -1; member !== node; ) {
          member = stack.pop() ?? node
          open[member] = 0
          members.push(member)
        }
        visit(members.sort((a, b) => a - b))
      }
    }
  }
}
