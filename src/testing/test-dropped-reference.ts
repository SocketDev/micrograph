import type { ReferenceReading } from './test-paths-reference.js'

const ENTRY = 0
const REMOVED = 1

/** §5's `dropped` nodes and packages of one reading, by dominance; undefined when it drops no node. */
export function referenceDropped(
  reading: ReferenceReading,
  isRemoved: (node: number) => boolean,
  packagesOf: (node: number) => readonly number[],
  asked: readonly number[],
): { readonly nodes: number[]; readonly packages: number[] } | undefined {
  const dominated = dominatedStates(reading, isRemoved)
  const kept = new Set(reading.states.flatMap(([, node], state) => (isRemoved(node) || dominated.has(state) ? [] : [node])))
  const nodes = [...new Set([...dominated].map(state => reading.states[state]?.[1] ?? -1))]
    .filter(node => !kept.has(node))
    .sort((a, b) => a - b)
  if (!nodes.length) {
    return undefined
  }
  const keptPackages = new Set([...kept].flatMap(packagesOf))
  const removed = reading.states.flatMap(([, node]) => (isRemoved(node) ? [node] : []))
  const packages = [...new Set([...nodes, ...removed].flatMap(packagesOf))]
    .filter(pkg => !keptPackages.has(pkg) && !asked.includes(pkg))
    .sort((a, b) => a - b)
  return { nodes, packages }
}

/** The states of `reading` its removed states dominate, by Cooper, Harvey and Kennedy's iterative data flow ("A Simple, Fast Dominance Algorithm", Figure 1), the removed states contracted to one vertex. */
export function dominatedStates(reading: ReferenceReading, isRemoved: (node: number) => boolean): Set<number> {
  const { states, edges, roots } = reading
  const vertexOf = states.map(([, node], at) => (isRemoved(node) ? REMOVED : at + 2))
  const size = states.length + 2
  const next: number[][] = Array.from({ length: size }, () => [])
  const previous: number[][] = Array.from({ length: size }, () => [])
  const link = (from: number, to: number) => {
    if (from !== to) {
      next[from]?.push(to)
      previous[to]?.push(from)
    }
  }
  for (const root of roots) {
    link(ENTRY, vertexOf[root] ?? -1)
  }
  for (const [from, to] of edges) {
    link(vertexOf[from] ?? -1, vertexOf[to] ?? -1)
  }
  const order = reversePostorder(next, size)
  const dom = new Map<number, Set<number>>([[ENTRY, new Set([ENTRY])]])
  for (let changed = true; changed; ) {
    changed = false
    for (const vertex of order) {
      if (vertex === ENTRY) {
        continue
      }
      let meet: Set<number> | undefined
      for (const from of previous[vertex] ?? []) {
        const known = dom.get(from)
        if (known) {
          meet = meet ? new Set([...meet].filter(each => known.has(each))) : new Set(known)
        }
      }
      const found = new Set([...(meet ?? []), vertex])
      const before = dom.get(vertex)
      if (!before || before.size !== found.size || [...found].some(each => !before.has(each))) {
        dom.set(vertex, found)
        changed = true
      }
    }
  }
  const dominated = new Set<number>()
  vertexOf.forEach((vertex, at) => {
    if (vertex !== REMOVED && dom.get(vertex)?.has(REMOVED)) {
      dominated.add(at)
    }
  })
  return dominated
}

function reversePostorder(next: readonly (readonly number[])[], size: number): number[] {
  const seen = new Array<boolean>(size).fill(false)
  const post: number[] = []
  const stack: [number, number][] = [[ENTRY, 0]]
  seen[ENTRY] = true
  while (stack.length) {
    const top = stack[stack.length - 1]
    if (!top) {
      break
    }
    const [vertex, at] = top
    const to = next[vertex]?.[at]
    if (to === undefined) {
      post.push(vertex)
      stack.pop()
      continue
    }
    top[1] = at + 1
    if (!seen[to]) {
      seen[to] = true
      stack.push([to, 0])
    }
  }
  return post.reverse()
}
