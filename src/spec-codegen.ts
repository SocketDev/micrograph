import type {
  GraphForm,
  GraphKind,
  GraphOverlaySet,
  GraphSlot,
  GraphSpec,
  GraphValueType,
} from './graph-spec.js'

export type GraphTypeNames = {
  // Prefixes every generated name.
  readonly prefix: string
  // Of the `const` listing the subject kinds.
  readonly subjectKinds: string
}

export type OverlayTypeNames = {
  readonly prefix: string
  readonly values: string
  readonly specs: string
  readonly subjectKinds: string
  readonly subjectKindsFrom: string
}

function pascal(name: string): string {
  return name
    .split(/[^A-Za-z0-9]+/)
    .map(part => part.charAt(0).toUpperCase() + part.slice(1))
    .join('')
}

function constant(name: string): string {
  return name
    .replace(/([a-z0-9])([A-Z])/g, '$1_$2')
    .replace(/[^A-Za-z0-9]+/g, '_')
    .toUpperCase()
}

function quoted(value: string): string {
  return `'${value.replace(/\\/g, '\\\\').replace(/'/g, "\\'")}'`
}

function key(name: string): string {
  return /^[A-Za-z_$][A-Za-z0-9_$]*$/.test(name) ? name : quoted(name)
}

function union(members: readonly string[], indent = ''): string {
  if (members.length === 0) {
    return 'never'
  }
  return members.length === 1
    ? (members[0] ?? 'never')
    : members.map(member => `\n${indent}  | ${member}`).join('')
}

function header(source: string): string {
  return `// Generated from ${source} by \`pnpm run generate\`.\n`
}

function formFields(
  kind: GraphKind,
  form: GraphForm,
  hostType: string,
): string[] {
  const fields = kind.strings.map(
    field =>
      `${key(field.name)}${field.optional ? '?' : ''}: ${field.host ? hostType : 'string'}`,
  )
  const present = (slot: GraphSlot) => form.allowed.has(slot.name)
  for (const slot of form.slots.filter(present)) {
    const optional = slot.required ? '' : '?'
    const type =
      slot.arity === 'one' || slot.arity === 'optional' ? 'number' : 'number[]'
    fields.push(`${key(slot.name)}${optional}: ${type}`)
  }
  kind.flagNames.forEach((flag, at) => {
    if (form.flags[at]) {
      fields.push(`${key(flag)}: true`)
    }
  })
  kind.flagNames.forEach((flag, at) => {
    if (!form.flags[at]) {
      fields.push(`${key(flag)}?: never`)
    }
  })
  for (const slot of form.slots.filter(slot => !present(slot))) {
    fields.push(`${key(slot.name)}?: never`)
  }
  return fields
}

function objectType(fields: readonly string[], indent: string): string {
  return `{\n${fields.map(field => `${indent}  ${field}\n`).join('')}${indent}}`
}

function inlineObject(fields: readonly string[]): string {
  return `{ ${fields.join('; ')} }`
}

function recordTypeName(prefix: string, kind: GraphKind, form: GraphForm) {
  return kind.forms.length === 1
    ? `${prefix}${pascal(kind.name)}`
    : `${prefix}${pascal(form.name)}${pascal(kind.name)}`
}

function nameMap(
  prefix: string,
  name: string,
  spec: GraphSpec,
  names: (kind: GraphKind) => readonly string[],
): string {
  const lines = spec.kinds.map(
    kind =>
      `  ${key(kind.name)}: ${names(kind).map(quoted).join(' | ') || 'never'}\n`,
  )
  return `export type ${prefix}${name} = {\n${lines.join('')}}\n`
}

/** The record, builder input, kind, edge and subject types of a graph spec. */
export function graphTypesSource(
  spec: GraphSpec,
  source: string,
  names: GraphTypeNames,
): string {
  const { prefix } = names
  const kindNames = spec.kinds.map(kind => kind.name)
  const blockKinds = spec.blocks.flatMap(block => spec.kinds[block] ?? [])
  const parts: string[] = [header(source)]
  parts.push(
    `export type ${prefix}Kind =${union(kindNames.map(quoted))}\n`,
    `export const ${constant(prefix)}_KIND_NAMES: readonly ${prefix}Kind[] = [\n${kindNames.map(name => `  ${quoted(name)},\n`).join('')}]\n`,
  )
  for (const kind of blockKinds) {
    for (const form of kind.forms) {
      const fields = [
        `${key(spec.typeMember)}: ${quoted(kind.name)}`,
        ...formFields(kind, form, 'string'),
      ]
      parts.push(
        `export type ${recordTypeName(prefix, kind, form)} = ${objectType(fields, '')}\n`,
      )
    }
    if (kind.forms.length > 1) {
      parts.push(
        `export type ${prefix}${pascal(kind.name)} =${union(kind.forms.map(form => recordTypeName(prefix, kind, form)))}\n`,
      )
    }
  }
  parts.push(
    `export type ${prefix}Node =${union(blockKinds.map(kind => `${prefix}${pascal(kind.name)}`))}\n`,
  )
  const inputs = spec.kinds.flatMap(kind =>
    kind.forms.map(form =>
      inlineObject([
        `kind: ${quoted(kind.name)}`,
        ...formFields(kind, form, 'P'),
      ]),
    ),
  )
  parts.push(`export type ${prefix}NodeInput<P> =${union(inputs)}\n`)
  parts.push(
    nameMap(prefix, 'SlotNames', spec, kind =>
      kind.defaultForm.slots.map(slot => slot.name),
    ),
    nameMap(prefix, 'Roles', spec, kind => kind.roles),
  )
  const subjects = [...spec.subjects.keys()]
  parts.push(
    `export type ${prefix}SubjectKind =${union(subjects.map(quoted))}\n`,
    `export const ${names.subjectKinds}: readonly ${prefix}SubjectKind[] = [\n${subjects.map(name => `  ${quoted(name)},\n`).join('')}]\n`,
  )
  return parts.join('\n')
}

function valueTypeSource(
  type: GraphValueType,
  prefix: string,
  top = false,
): string {
  switch (type.type) {
    case 'ref':
      return `${prefix}${pascal(type.name)}`
    case 'string':
      return 'string'
    case 'natural':
      return 'number'
    case 'true':
      return 'true'
    case 'enum':
      return top
        ? union(type.values.map(quoted))
        : type.values.map(quoted).join(' | ')
    case 'map':
      return `Readonly<Record<string, ${valueTypeSource(type.values, prefix)}>>`
    case 'object': {
      const fields = [...type.properties].map(
        ([name, property]) =>
          `${key(name)}${type.required.includes(name) ? '' : '?'}: ${valueTypeSource(property, prefix)}`,
      )
      return inlineObject(fields)
    }
  }
}

/** The value types and typed registry entries of an overlay set. */
export function overlayTypesSource(
  set: GraphOverlaySet,
  source: string,
  names: OverlayTypeNames,
): string {
  const { prefix, values, specs } = names
  const parts: string[] = [
    header(source),
    [
      `import { compileOverlaySet, graphOverlayCheck } from './graph-spec.js'`,
      `import { ${names.subjectKinds} } from '${names.subjectKindsFrom}'`,
      `import json from './${source}' with { type: 'json' }`,
      '',
      `import type { RichSBOMOverlaySpec } from './overlay-registry.js'`,
      '',
    ].join('\n'),
  ]
  for (const type of set.types) {
    const comment = type.description ? `// ${type.description}\n` : ''
    parts.push(
      `${comment}export type ${prefix}${pascal(type.name)} =${spaced(valueTypeSource(type.value, prefix, true))}\n`,
    )
    if (type.value.type === 'enum') {
      parts.push(
        `export const ${constant(prefix + pascal(type.name))}_VALUES: readonly ${prefix}${pascal(type.name)}[] = [\n${type.value.values.map(value => `  ${quoted(value)},\n`).join('')}]\n`,
      )
    }
  }
  const fields = set.overlays.map(
    overlay =>
      `${key(overlay.name)}: ${valueTypeSource(overlay.value, prefix)}`,
  )
  parts.push(`export type ${values} = ${objectType(fields, '')}\n`)
  parts.push(
    `const SET = compileOverlaySet(json, ${names.subjectKinds})\n`,
    set.overlays
      .map(
        overlay =>
          `const ${checkName(overlay.name)} = graphOverlayCheck(SET, ${quoted(overlay.name)})\n`,
      )
      .join(''),
  )
  const typed = set.overlays.map(
    overlay =>
      `  readonly ${key(overlay.name)}: RichSBOMOverlaySpec<${values}[${quoted(overlay.name)}]> & {\n    readonly subject: ${quoted(overlay.subject)}\n  }\n`,
  )
  const entries = set.overlays.map(overlay =>
    [
      `  ${key(overlay.name)}: {`,
      `    subject: ${quoted(overlay.subject)},`,
      `    repeatable: ${overlay.repeatable},`,
      `    written: ${overlay.written},`,
      `    isValue: (value: unknown): value is ${values}[${quoted(overlay.name)}] =>`,
      `      ${checkName(overlay.name)}(value),`,
      '  },',
      '',
    ].join('\n'),
  )
  parts.push(
    `export const ${specs}: {\n${typed.join('')}} = {\n${entries.join('')}}\n`,
  )
  return parts.join('\n')
}

function spaced(source: string): string {
  return source.startsWith('\n') ? source : ` ${source}`
}

function checkName(name: string): string {
  return `IS_${constant(name)}`
}
