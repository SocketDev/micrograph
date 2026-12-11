type Fields = { readonly [name: string]: unknown }

export function fieldsAt(doc: readonly unknown[], at: number): Fields {
  const record = doc[at]
  return typeof record === 'object' && record !== null && !Array.isArray(record) ? { ...record } : {}
}

export function numbers(value: unknown): number[] {
  return Array.isArray(value) ? value.filter(item => typeof item === 'number') : []
}

function numberOf(value: unknown): number | undefined {
  return typeof value === 'number' ? value : undefined
}

export type ReferenceWalk = {
  readonly size: number
  readonly sources: readonly number[]
  roots(source: number): readonly number[]
  steps(source: number, node: number): readonly number[]
  crossesInto(node: number): number | undefined
  enter(into: number): readonly number[]
  name(source: number): string | undefined
}

type WalkFields = {
  readonly type: string
  readonly from: string
  readonly roots: string
  readonly step: string
  readonly rewrite?: { readonly slot: string; readonly from: string; readonly to: string }
  readonly cross?: { readonly into: string; readonly via: string; readonly enter: string; readonly match: string }
}

function referenceWalk(doc: readonly unknown[], fields: WalkFields): ReferenceWalk {
  const records = doc.map((_, at) => fieldsAt(doc, at))
  const of = (kind: string) => records.flatMap((record, at) => (record[fields.type] === kind ? [at] : []))
  const sources = of(fields.from)
  const rewrites = new Map<number, Map<number, number>>()
  const rewrite = fields.rewrite
  for (const source of sources) {
    const to = new Map<number, number>()
    if (rewrite) {
      for (const pair of numbers(records[source]?.[rewrite.slot])) {
        const from = numberOf(records[pair]?.[rewrite.from])
        const target = numberOf(records[pair]?.[rewrite.to])
        if (from !== undefined && target !== undefined) {
          to.set(from, target)
        }
      }
    }
    rewrites.set(source, to)
  }
  const walk = {
    size: doc.length,
    sources,
    roots: (source: number) => numbers(records[source]?.[fields.roots]),
    steps: (source: number, node: number) => {
      const to = rewrites.get(source)
      return numbers(records[node]?.[fields.step]).map(child => to?.get(child) ?? child)
    },
  }
  const cross = fields.cross
  if (!cross) {
    return { ...walk, crossesInto: () => undefined, enter: () => [], name: () => undefined }
  }
  const intos = new Set(of(cross.into))
  return {
    ...walk,
    crossesInto: node => {
      const into = numberOf(records[node]?.[cross.via])
      return into !== undefined && intos.has(into) ? into : undefined
    },
    enter: into => numbers(records[into]?.[cross.enter]),
    name: source => {
      const name = records[source]?.[cross.match]
      return typeof name === 'string' ? name : undefined
    },
  }
}

export function groupWalk(doc: readonly unknown[]): ReferenceWalk {
  return referenceWalk(doc, {
    type: 'type',
    from: 'dependencyGroup',
    roots: 'direct',
    step: 'dependsOn',
    rewrite: { slot: 'replacements', from: 'from', to: 'to' },
    cross: { into: 'member', via: 'member', enter: 'dependencyGroups', match: 'name' },
  })
}

export function unreachedWalk(doc: readonly unknown[]): ReferenceWalk {
  return referenceWalk(doc, {
    type: 'type',
    from: 'workspace',
    roots: 'unreached',
    step: 'dependsOn',
  })
}

export function routeWalk(doc: readonly unknown[]): ReferenceWalk {
  return referenceWalk(doc, {
    type: 'type',
    from: 'route',
    roots: 'starts',
    step: 'next',
    rewrite: { slot: 'detours', from: 'skip', to: 'take' },
    cross: { into: 'region', via: 'region', enter: 'routes', match: 'label' },
  })
}

export function stepEdges(doc: readonly unknown[], typeMember: string, kind: string, step: string): Map<number, number[]> {
  const edges = new Map<number, number[]>()
  doc.forEach((_, at) => {
    const fields = fieldsAt(doc, at)
    if (fields[typeMember] === kind) {
      edges.set(at, numbers(fields[step]))
    }
  })
  return edges
}

export function transposed(edges: Map<number, number[]>): Map<number, number[]> {
  const back = new Map<number, number[]>()
  for (const [from, targets] of edges) {
    for (const to of targets) {
      const into = back.get(to) ?? []
      into.push(from)
      back.set(to, into)
    }
  }
  return back
}

// ⋃ Eᵏ(seeds) for k from 1 to depth; past as many steps as nodes, no walk reaches a node first.
export function stepsReference(edges: Map<number, number[]>, seeds: readonly number[], depth: number, size: number): number[] {
  const found = new Set<number>()
  let image = new Set(seeds)
  for (let k = 1; k <= Math.min(depth, size); k++) {
    image = new Set([...image].flatMap(node => edges.get(node) ?? []))
    image.forEach(node => found.add(node))
  }
  return [...found].sort((a, b) => a - b)
}

// Leaf dependencies at even positions are unresolved, so the caveat has nodes to find.
export function withUnresolved(doc: readonly unknown[]): unknown[] {
  return doc.map((record, at) => {
    const fields = fieldsAt(doc, at)
    return fields.type === 'dependency' && 'package' in fields && !('dependsOn' in fields) && at % 2 === 0
      ? { ...fields, unresolved: true }
      : record
  })
}
