import { compareCodeUnits } from './canonical-json.js'
import type { LockfileEncoding, LockfileOrder } from './lockfile-encoding.js'
import type { RichSBOMBatch, RichSBOMStore } from './store.js'

export type LockfileSubject = { package: number } | { member: string }

type Content = {
  readonly subject: LockfileSubject
  readonly label: number
}

export class LockfileContents<P> implements LockfileOrder {
  private readonly contents: Content[] = []
  private readonly packageLabels = new Map<number, number>()
  private readonly memberLabels = new Map<string, number>()
  private readonly subjects: LockfileSubject[] = []
  private readonly ids = new Map<number, string>()

  constructor(private readonly store: RichSBOMStore<P>) {}

  // A dependency's content is its package or member alone: locations are
  // overlays, no identity.
  content(subject: LockfileSubject): number {
    let label =
      'package' in subject
        ? this.packageLabels.get(subject.package)
        : this.memberLabels.get(subject.member)
    if (label === undefined) {
      label = this.subjects.push(subject) - 1
      this.contents.push({ subject, label })
      if ('package' in subject) {
        this.packageLabels.set(subject.package, label)
      } else {
        this.memberLabels.set(subject.member, label)
      }
    }
    return label
  }

  of(content: number): Content {
    const found = this.contents[content]
    if (!found) {
      throw new Error(`No content ${content}`)
    }
    return found
  }

  labelOf(content: number): number {
    return this.of(content).label
  }

  compareLabels(a: number, b: number): number {
    if (a === b) {
      return 0
    }
    const left = this.subjects[a]
    const right = this.subjects[b]
    if (!left || !right) {
      throw new Error(`No package or member ${left ? b : a}`)
    }
    if ('package' in left && 'package' in right) {
      return compareCodeUnits(this.id(left.package), this.id(right.package))
    }
    if ('member' in left && 'member' in right) {
      return compareCodeUnits(left.member, right.member)
    }
    return 'package' in left ? -1 : 1
  }

  compareContents(a: number, b: number): number {
    return this.compareLabels(this.labelOf(a), this.labelOf(b))
  }

  private id(pkg: number): string {
    let found = this.ids.get(pkg)
    if (found === undefined) {
      const node = this.store.readStored(pkg)
      if (node.kind !== 'package') {
        throw new Error(`Node ${pkg} is not a package`)
      }
      found = node.id
      this.ids.set(pkg, found)
    }
    return found
  }
}

export type LockfileRefs = {
  readonly dependency: (index: number) => number
  readonly groups: { direct: number[]; replacements: number[] }[]
  readonly unreached: number[]
}

export function defineLockfile<P>(
  batch: RichSBOMBatch<P>,
  contents: LockfileContents<P>,
  encoding: LockfileEncoding,
  member: (key: string) => number,
): LockfileRefs {
  const refs = Array.from(encoding.contents, () => batch.reserve())
  const dependency = (index: number) => {
    const ref = refs[index]
    if (ref === undefined) {
      throw new Error(`No dependency ${index}`)
    }
    return ref
  }
  for (const [index, content] of encoding.contents.entries()) {
    const { subject } = contents.of(content)
    const rest = {
      dependsOn: Array.from(encoding.dependsOn[index] ?? [], dependency),
    }
    batch.define(
      dependency(index),
      'package' in subject
        ? { kind: 'dependency', package: subject.package, ...rest }
        : { kind: 'dependency', member: member(subject.member), ...rest },
    )
  }
  return {
    dependency,
    groups: encoding.groups.map(({ direct, replacements }) => ({
      direct: direct.map(dependency),
      replacements: replacements.map(([from, to]) =>
        batch.add({
          kind: 'replacement',
          from: dependency(from),
          to: dependency(to),
        }),
      ),
    })),
    unreached: encoding.unreached.map(dependency),
  }
}
