import { microSBOMListFlags } from '../format/document.js'
import { compareCodeUnits } from '../util/canonical-json.js'
import type { LockfileEncoding, LockfileOrder } from './lockfile-encoding.js'
import type { MicroSBOMListFlags } from '../format/document.js'
import type { MicroSBOMBatch, MicroSBOMStore } from '../store/store.js'

export type LockfileSubject =
  | ({ package: number } & MicroSBOMListFlags)
  | { member: string }

const UNRESOLVED = 1
const INCOMPLETE = 2
const FLAG_BITS = 2
const FLAG_MASK = (1 << FLAG_BITS) - 1

type Content = {
  readonly subject: LockfileSubject
  readonly label: number
}

export class LockfileContents<P> implements LockfileOrder {
  private readonly packageLabels = new Map<number, number>()
  private readonly memberLabels = new Map<string, number>()
  private readonly subjects: LockfileSubject[] = []
  private readonly ids = new Map<number, string>()

  constructor(private readonly store: MicroSBOMStore<P>) {}

  // A dependency's content is its package or member and its flags:
  // locations are overlays, no identity.
  content(subject: LockfileSubject): number {
    const bits =
      'package' in subject
        ? (subject.unresolved ? UNRESOLVED : 0) |
          (subject.incomplete ? INCOMPLETE : 0)
        : 0
    return (this.label(subject) << FLAG_BITS) | bits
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
    const label = content >> FLAG_BITS
    const subject = this.subjects[label]
    if (!subject) {
      throw new Error(`No content ${content}`)
    }
    if (!('package' in subject)) {
      return { subject, label }
    }
    const flags = microSBOMListFlags({
      unresolved: (content & UNRESOLVED) !== 0,
      incomplete: (content & INCOMPLETE) !== 0,
    })
    return { subject: { package: subject.package, ...flags }, label }
  }

  labelOf(content: number): number {
    return content >> FLAG_BITS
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
    return (
      this.compareLabels(a >> FLAG_BITS, b >> FLAG_BITS) ||
      (a & FLAG_MASK) - (b & FLAG_MASK)
    )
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
  batch: MicroSBOMBatch<P>,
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
    batch.define(
      dependency(index),
      'package' in subject
        ? { kind: 'dependency', ...subject, dependsOn }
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
