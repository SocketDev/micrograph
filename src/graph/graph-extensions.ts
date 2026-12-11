import { GraphSpecError } from './graph-spec.js'

import type {
  GraphExtensionUse,
  GraphNodeAccess,
  GraphSpec,
  GraphSubject,
  GraphWalk,
} from './graph-spec.js'

export type GraphOverlayPaths = {
  readonly subject: GraphSubject
  readonly paths: readonly (readonly number[])[]
}

export type GraphExtensionInput = {
  readonly nodes: GraphNodeAccess
  readonly size: number
  ofKind(kind: number): readonly number[]
  // Undefined when the host does not know the overlay or cannot read it.
  overlayPaths(name: string): GraphOverlayPaths | undefined
}

export type GraphExtensionBreak = {
  readonly at: number
  readonly detail: string
}

export type GraphExtensionCheck = (
  input: GraphExtensionInput,
) => Promise<readonly GraphExtensionBreak[]>

/**
 * A check the spec names but cannot state in its own terms. `bind` resolves
 * the spec's parameters once and refuses any that do not fit.
 */
export type GraphExtension = {
  readonly name: string
  bind(params: GraphExtensionParams): GraphExtensionCheck
}

export type GraphBoundExtension = {
  readonly rule: string
  readonly check: GraphExtensionCheck
}

export class GraphExtensionParams {
  constructor(
    readonly spec: GraphSpec,
    private readonly use: GraphExtensionUse,
  ) {}

  private fail(detail: string): never {
    throw new GraphSpecError(`Spec extension ${this.use.name}: ${detail}`)
  }

  text(name: string): string {
    const value = this.use.params.get(name)
    return typeof value === 'string' ? value : this.fail(`has no ${name}`)
  }

  texts(name: string): readonly string[] {
    const value = this.use.params.get(name)
    return Array.isArray(value) ? value : this.fail(`has no list ${name}`)
  }

  kind(name: string): number {
    const kind = this.spec.kindIndex.get(this.text(name))
    return kind ?? this.fail(`names no kind for ${name}`)
  }

  kinds(name: string): readonly number[] {
    return this.texts(name).map(
      kind =>
        this.spec.kindIndex.get(kind) ?? this.fail(`names no kind ${kind}`),
    )
  }

  slot(kind: number, name: string): number {
    const role = this.text(name)
    const slot = this.spec.kinds[kind]?.roles.indexOf(role) ?? -1
    return slot >= 0 ? slot : this.fail(`names no slot ${role}`)
  }

  targetOf(kind: number, slot: number): number {
    return this.spec.kinds[kind]?.defaultForm.slots[slot]?.targetKind ?? -1
  }

  flags(kind: number, name: string): readonly number[] {
    return this.texts(name).map(flag => {
      const at = this.spec.kinds[kind]?.flagNames.indexOf(flag) ?? -1
      return at >= 0 ? at : this.fail(`names no flag ${flag}`)
    })
  }

  walk(name: string): GraphWalk {
    const walk = this.spec.walks.get(this.text(name))
    return walk ?? this.fail(`names no walk for ${name}`)
  }

  expect(holds: boolean, detail: string): void {
    if (!holds) {
      this.fail(detail)
    }
  }
}

export function bindGraphExtensions(
  spec: GraphSpec,
  registered: readonly GraphExtension[],
): readonly GraphBoundExtension[] {
  return spec.extensions.map(use => {
    const extension = registered.find(({ name }) => name === use.name)
    if (!extension) {
      throw new GraphSpecError(
        `Spec extension ${use.name} has no registered check`,
      )
    }
    return {
      rule: use.rule,
      check: extension.bind(new GraphExtensionParams(spec, use)),
    }
  })
}
