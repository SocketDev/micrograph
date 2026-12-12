import type {
  GraphEdgeSet,
  GraphPathTrie,
  GraphRecordBlock,
  GraphSpec,
  GraphSubjectLevel,
  GraphWalkFlag,
} from '../../src/graph/graph-spec.js'

function tries(list: readonly GraphPathTrie[], depth = 0): unknown[] {
  return list.flatMap(({ slot, leaf, below }) => [{ depth, slot, leaf }, ...tries(below, depth + 1)])
}

function edgeSet({ rule, edges }: GraphEdgeSet): unknown {
  return {
    rule,
    edges: edges.map(({ kind, slot, form, withinCycle }) => ({ kind, slot, form: form ?? null, withinCycle })),
  }
}

function walkFlag(flag: GraphWalkFlag | undefined): unknown {
  return flag === undefined ? null : { node: flag.node ?? null, from: flag.from ?? null }
}

function level(at: GraphSubjectLevel): unknown {
  switch (at.type) {
    case 'block':
      return { type: 'block', kind: at.kind }
    case 'slot':
      return { type: 'slot', slot: at.slot, kind: at.kind }
    case 'walk':
      return { type: 'walk', walk: at.walk.name, kind: at.kind }
    case 'union':
      return {
        type: 'union',
        parts: at.parts.map(part =>
          'each' in part ? { each: part.each, walk: part.walk.name } : { level: part.level, walk: part.walk.name },
        ),
        kind: at.kind,
      }
    case 'reach':
      return {
        type: 'reach',
        roots: tries(at.roots),
        step: at.step,
        collect: tries(at.collect),
        reached: at.reached,
        kind: at.kind,
      }
  }
}

function recordBlock({ name, key, keys }: GraphRecordBlock) {
  return { name, key, keys: Object.fromEntries(keys) }
}

/** A compiled spec as the native build's `NativeSpec.compiled` writes it. */
export function describeGraphSpec(spec: GraphSpec): unknown {
  const { reachedWithin: within, numbering, domain, rebinding } = spec
  return {
    name: spec.name,
    version: spec.version,
    inputTypeMember: spec.inputTypeMember,
    rules: spec.rules,
    kinds: spec.kinds.map(kind => ({
      index: kind.index,
      name: kind.name,
      block: kind.block,
      blockKey: kind.blockKey,
      keys: Object.fromEntries(kind.keys),
      strings: kind.strings.map(({ name, key, optional, host }) => ({ name, key, optional, host })),
      flagNames: kind.flagNames,
      flagKeys: kind.flagKeys,
      identity: kind.identity,
      roles: kind.roles,
      arities: kind.arities,
      forms: kind.forms.map(form => ({
        index: form.index,
        name: form.name,
        slots: form.slots.map(({ role, name, key, arity, required, target, targetKind }) => ({
          role,
          name,
          key,
          arity,
          required,
          target,
          targetKind,
        })),
        flags: form.flags,
        parse: form.parse,
        required: form.required,
        allowed: [...form.allowed],
      })),
      defaultForm: kind.defaultForm.index,
      discriminators: kind.discriminators,
      cyclic: kind.cyclic,
    })),
    blocks: spec.blocks,
    declarations: recordBlock(spec.declarations),
    chunks: recordBlock(spec.chunks),
    overlays: recordBlock(spec.overlays),
    roots: spec.roots,
    stringColumns: spec.stringColumns,
    nodeRules: spec.nodeRules.map(rules =>
      rules.map(({ rule, detail, builder, test }) => ({ rule, detail, builder, test })),
    ),
    cycles: edgeSet(spec.cycles),
    references: edgeSet(spec.references),
    reachedWithin: within
      ? {
          rule: within.rule,
          scope: within.scope,
          within: within.within,
          listed: tries(within.listed),
          own: tries(within.own),
          step: within.step,
          kind: within.kind,
          form: within.form,
          target: within.target,
        }
      : null,
    numbering: numbering
      ? { rule: numbering.rule, kind: numbering.kind, step: numbering.step, roots: tries(numbering.roots) }
      : null,
    walks: [...spec.walks.values()].map(walk => ({
      name: walk.name,
      from: walk.from,
      roots: walk.roots,
      step: walk.step,
      node: walk.node,
      rewrite: walk.rewrite ?? null,
      cross: walk.cross ?? null,
      unresolved: walkFlag(walk.unresolved),
      incomplete: walkFlag(walk.incomplete),
    })),
    subjects: [...spec.subjects.values()].map(subject => ({
      name: subject.name,
      levels: subject.levels.map(level),
      kinds: subject.kinds,
      keys: subject.keys,
    })),
    lifts: spec.lifts,
    domain: domain
      ? {
          walk: domain.walk,
          package: domain.package,
          dependencies: domain.dependencies,
          uses: domain.uses ?? null,
          unreached: domain.unreached ?? null,
          workspace: domain.workspace ?? null,
          reads: domain.reads ?? null,
        }
      : null,
    rebinding: rebinding
      ? {
          match: [...rebinding.match].map(([kind, match]) =>
            'position' in match
              ? { kind, position: true }
              : { kind, identity: match.identity, via: match.via ?? null },
          ),
          via: [...rebinding.via].map(([kind, slot]) => ({ kind, slot })),
          prefixes: [...rebinding.prefixes],
        }
      : null,
    extensions: spec.extensions.map(({ name, rule, params }) => ({
      name,
      rule,
      params: [...params].map(([param, value]) => ({ name: param, value })),
    })),
  }
}
