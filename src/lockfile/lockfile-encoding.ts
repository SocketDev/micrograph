import { engine } from '../engine/engine.js'
import { engineCall } from '../graph/graph-errors.js'

import type { NativeLockfileWorkspace } from '../query/graph-query-native.js'

export type LockfileGraph = {
  readonly contents: Int32Array
  readonly childStart: Uint32Array
  readonly children: Uint32Array
}

export function lockfileGraph(contents: readonly number[], children: readonly (readonly number[])[]): LockfileGraph {
  return { contents: Int32Array.from(contents), childStart: startsOf(children), children: Uint32Array.from(children.flat()) }
}

/**
 * A content is a package or member, its label, shifted left by `flagBits`, plus a bit per flag.
 * Contents compare by label, then by their flag bits.
 */
export type LockfileOrder = {
  readonly flagBits: number
  // §5's tie order of packages and members.
  compareLabels(a: number, b: number): number
}

export type LockfileMember = {
  readonly groups: number[]
  readonly declarations: number[][]
  // -1 where the group's tree does not reach the position.
  readonly uses: number[][]
}

export type LockfileEncoding = {
  readonly contents: Int32Array
  readonly dependsOn: Uint32Array[]
  readonly dependencyOf: Int32Array
  readonly groups: {
    readonly direct: number[]
    // Sorted by from.
    readonly replacements: [number, number][]
  }[]
  readonly unreached: number[]
}

function startsOf(lists: readonly (readonly number[])[]): Uint32Array {
  const starts = new Uint32Array(lists.length + 1)
  for (const [at, list] of lists.entries()) {
    starts[at + 1] = (starts[at] ?? 0) + list.length
  }
  return starts
}

function split(starts: Uint32Array, values: Uint32Array): number[][] {
  return Array.from({ length: starts.length - 1 }, (_, at) => Array.from(values.subarray(starts[at], starts[at + 1])))
}

export class LockfileWorkspace {
  private readonly encoder: NativeLockfileWorkspace
  private readonly labels = new Set<number>()

  constructor(private readonly order: LockfileOrder) {
    this.encoder = new (engine().NativeLockfileWorkspace)(order.flagBits)
  }

  async addMember(
    graph: LockfileGraph,
    groupDirects: readonly (readonly number[])[],
    declarations: readonly number[] = [],
    asked: readonly number[] = [],
  ): Promise<LockfileMember> {
    for (const content of graph.contents) {
      this.labels.add(content >> this.order.flagBits)
    }
    const added = await engineCall(this.encoder.addMember(
      graph.contents,
      graph.childStart,
      graph.children,
      startsOf(groupDirects),
      Uint32Array.from(groupDirects.flat()),
      Uint32Array.from(declarations),
      Uint32Array.from(asked),
    ))
    return {
      groups: Array.from(added.groups),
      declarations: split(added.declarationStarts, added.declarations),
      uses: Array.from(added.groups, (_, group) => Array.from(added.uses.subarray(group * asked.length, (group + 1) * asked.length))),
    }
  }

  async finish(): Promise<LockfileEncoding> {
    const labels = [...this.labels].sort((a, b) => this.order.compareLabels(a, b))
    const rank = new Uint32Array(labels.reduce((size, label) => Math.max(size, label + 1), 0))
    for (const [at, label] of labels.entries()) {
      rank[label] = at
    }
    const encoding = await engineCall(this.encoder.finish(rank))
    const replacements = split(encoding.replacementStarts, encoding.replacements)
    return {
      contents: encoding.contents,
      dependsOn: Array.from({ length: encoding.dependsOnStarts.length - 1 }, (_, at) =>
        encoding.dependsOn.subarray(encoding.dependsOnStarts[at], encoding.dependsOnStarts[at + 1]),
      ),
      dependencyOf: encoding.dependencyOf,
      groups: split(encoding.directStarts, encoding.direct).map((direct, group) => ({
        direct,
        replacements: Array.from({ length: (replacements[group]?.length ?? 0) / 2 }, (_, at): [number, number] => [
          replacements[group]?.[2 * at] ?? -1,
          replacements[group]?.[2 * at + 1] ?? -1,
        ]),
      })),
      unreached: Array.from(encoding.unreached),
    }
  }
}
