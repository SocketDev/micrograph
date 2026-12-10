import { compareCodeUnits } from '../util/canonical-json.js'
import type { LockfileEncoding, LockfileOrder } from './lockfile-encoding.js'
import type { RichSBOMBatch, RichSBOMStore } from '../store/store.js'

export type LockfileSubject =
  | { package: number; unresolved?: true }
  | { member: string }

type Content = {
  readonly subject: LockfileSubject
  readonly label: number
}

export class LockfileContents<P> implements LockfileOrder {
  private readonly packageLabels = new Map<number, number>()
  private readonly memberLabels = new Map<string, number>()
  private readonly subjects: LockfileSubject[] = []
  private readonly ids = new Map<number, string>()

  constructor(private readonly store: RichSBOMStore<P>) {}

  // A dependency's content is its package or member and whether it is
  // unresolved: locations are overlays, no identity.
  content(subject: LockfileSubject): number {
    const unresolved = 'package' in subject && subject.unresolved === true
    return this.label(subject) * 2 + Number(unresolved)
  }

  private label(subject: LockfileSubject): number {
    let label =
      'package' in subject
        ? this.packageLabels.get(subject.package)
        : this.memberLabels.get(subject.member)
    if (label === undefined) {
      label =
        this.subjects.push(
          'package' in subject ? { package: subject.package } : subject,
        ) - 1
      if ('package' in subject) {
        this.packageLabels.set(subject.package, label)
      } else {
        this.memberLabels.set(subject.member, label)
      }
    }
    return label
  }

  of(content: number): Content {
    const label = content >> 1
    const subject = this.subjects[label]
    if (!subject) {
      throw new Error(`No content ${content}`)
    }
    return {
      subject:
        content & 1 && 'package' in subject
          ? { package: subject.package, unresolved: true }
          : subject,
      label,
    }
  }

  labelOf(content: number): number {
    return content >> 1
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
    return this.compareLabels(a >> 1, b >> 1) || (a & 1) - (b & 1)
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
    const dependsOn = Array.from(encoding.dependsOn[index] ?? [], dependency)
    if ('package' in subject && subject.unresolved) {
      if (dependsOn.length) {
        throw new Error(`Unresolved dependency ${index} brings in dependencies`)
      }
      batch.define(dependency(index), {
        kind: 'dependency',
        package: subject.package,
        unresolved: true,
      })
      continue
    }
    batch.define(
      dependency(index),
      'package' in subject
        ? { kind: 'dependency', package: subject.package, dependsOn }
        : { kind: 'dependency', member: member(subject.member), dependsOn },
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
