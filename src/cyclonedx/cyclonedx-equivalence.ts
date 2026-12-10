import { isObject } from '../format/document.js'
import { canonicalJson, compareCodeUnits, isJsonValue } from '../util/canonical-json.js'

/**
 * Where two CycloneDX JSON BOMs first differ, or `undefined` when they are
 * equivalent: equal as JSON values, but for the order of the inventory's
 * `components` lists, of `dependencies` and of each entry's `dependsOn`, and
 * for each of those lists being empty or absent. The JSON Pointer indexes
 * those lists in the order the check sorts them in.
 */
export function cycloneDXDifference(a: unknown, b: unknown): string | undefined {
  if (!isJsonValue(a) || !isJsonValue(b)) {
    throw new TypeError('A BOM holds a value JSON cannot')
  }
  const keys: Keys = new Map()
  return firstDifference(inventoryInOrder(a, keys), inventoryInOrder(b, keys))
}

// Keys name sorted subtrees, so equal ones sort alike in both BOMs; a key is
// built from its children's keys, not their text, to stay linear in depth.
type Keys = Map<string, number>

function keyOf(keys: Keys, text: string): number {
  let key = keys.get(text)
  if (key === undefined) {
    key = keys.size
    keys.set(text, key)
  }
  return key
}

function inventoryInOrder(bom: unknown, keys: Keys): unknown {
  if (!isObject(bom)) {
    return bom
  }
  const metadata = bom['metadata']
  const component = isObject(metadata) ? metadata['component'] : undefined
  return withMembers(bom, {
    ...(isObject(metadata) && component !== undefined
      ? { metadata: withMembers(metadata, { component: componentsInOrder([component], keys)[0] }) }
      : {}),
    components: Array.isArray(bom['components'])
      ? nonEmpty(componentsInOrder(bom['components'], keys))
      : bom['components'],
    dependencies: listInOrder(bom['dependencies'], entry =>
      isObject(entry)
        ? withMembers(entry, { dependsOn: listInOrder(entry['dependsOn'], ref => ref) })
        : entry,
    ),
  })
}

function componentsInOrder(list: readonly unknown[], keys: Keys): unknown[] {
  const order: unknown[] = []
  const stack = [...list]
  for (let next = stack.pop(); next !== undefined; next = stack.pop()) {
    order.push(next)
    const nested = isObject(next) ? next['components'] : undefined
    if (Array.isArray(nested)) {
      for (const element of nested) {
        stack.push(element)
      }
    }
  }
  const done = new Map<unknown, { ordered: unknown; key: number }>()
  const sorted = (elements: readonly unknown[]) =>
    elements
      .map(element => {
        const found = done.get(element)
        if (!found) {
          throw new Error('A component is ordered before what it lists')
        }
        return found
      })
      .sort((x, y) => x.key - y.key)
  for (const element of order.reverse()) {
    if (!isObject(element)) {
      done.set(element, { ordered: element, key: keyOf(keys, `!${canonicalJson(element)}`) })
      continue
    }
    const nested = element['components']
    if (!Array.isArray(nested)) {
      done.set(element, { ordered: element, key: keyOf(keys, `${canonicalJson(element)}#`) })
      continue
    }
    const children = sorted(nested)
    const shallow = canonicalJson(withMembers(element, { components: undefined }))
    done.set(element, {
      ordered: withMembers(element, { components: nonEmpty(children.map(({ ordered }) => ordered)) }),
      key: keyOf(keys, `${shallow}#${children.map(({ key }) => key).join(',')}`),
    })
  }
  return sorted(list).map(({ ordered }) => ordered)
}

function nonEmpty(list: unknown[]): unknown[] | undefined {
  return list.length ? list : undefined
}

// A list that is not an array is left as it is, to differ where it differs.
function listInOrder(
  list: unknown,
  inOrder: (element: unknown) => unknown,
): unknown {
  if (!Array.isArray(list)) {
    return list
  }
  const elements: unknown[] = list
  return nonEmpty(
    elements
      .map(element => {
        const ordered = inOrder(element)
        return { ordered, text: canonicalJson(ordered) }
      })
      .sort((x, y) => compareCodeUnits(x.text, y.text))
      .map(({ ordered }) => ordered),
  )
}

function withMembers(
  object: Readonly<Record<string, unknown>>,
  members: Readonly<Record<string, unknown>>,
): Readonly<Record<string, unknown>> {
  return Object.fromEntries([
    ...Object.entries(object).filter(([name]) => !Object.hasOwn(members, name)),
    ...Object.entries(members).filter(([, value]) => value !== undefined),
  ])
}

function firstDifference(a: unknown, b: unknown): string | undefined {
  const stack: { a: unknown; b: unknown; at: string; missing?: true }[] = [{ a, b, at: '' }]
  for (let next = stack.pop(); next; next = stack.pop()) {
    const { at } = next
    if (next.missing) {
      return at
    }
    if (Array.isArray(next.a) && Array.isArray(next.b)) {
      const left: unknown[] = next.a
      const right: unknown[] = next.b
      if (left.length !== right.length) {
        return at
      }
      for (let index = left.length - 1; index >= 0; index--) {
        stack.push({ a: left[index], b: right[index], at: `${at}/${index}` })
      }
    } else if (isObject(next.a) && isObject(next.b)) {
      const names = [...new Set([...Object.keys(next.a), ...Object.keys(next.b)])]
      for (const name of names.sort(compareCodeUnits).reverse()) {
        const missing = !Object.hasOwn(next.a, name) || !Object.hasOwn(next.b, name)
        stack.push({
          a: next.a[name],
          b: next.b[name],
          at: `${at}/${pointerToken(name)}`,
          ...(missing ? { missing } : {}),
        })
      }
    } else if (canonicalJson(next.a) !== canonicalJson(next.b)) {
      return at
    }
  }
  return undefined
}

// RFC 6901, section 3.
function pointerToken(name: string): string {
  return name.replaceAll('~', '~0').replaceAll('/', '~1')
}
