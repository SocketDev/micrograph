import { canonicalJson, compareCodeUnits } from '../util/canonical-json.js'

/**
 * Where two CycloneDX JSON BOMs first differ, or `undefined` when they are
 * equivalent: equal as JSON values, but for the order of the inventory's
 * `components` lists, of `dependencies` and of each entry's `dependsOn`, and
 * for each of those lists being empty or absent. The JSON Pointer indexes
 * those lists sorted by their elements' canonical JSON.
 */
export function cycloneDXDifference(a: unknown, b: unknown): string | undefined {
  return firstDifference(inventoryInOrder(a), inventoryInOrder(b))
}

function inventoryInOrder(bom: unknown): unknown {
  if (!isObject(bom)) {
    return bom
  }
  const metadata = bom['metadata']
  const component = isObject(metadata) ? metadata['component'] : undefined
  return withMembers(bom, {
    ...(isObject(metadata) && component !== undefined
      ? { metadata: withMembers(metadata, { component: componentInOrder(component) }) }
      : {}),
    components: listInOrder(bom['components'], componentInOrder),
    dependencies: listInOrder(bom['dependencies'], entry =>
      isObject(entry)
        ? withMembers(entry, { dependsOn: listInOrder(entry['dependsOn'], ref => ref) })
        : entry,
    ),
  })
}

function componentInOrder(root: unknown): unknown {
  const order: Readonly<Record<string, unknown>>[] = []
  const stack = [root]
  for (let next = stack.pop(); next !== undefined; next = stack.pop()) {
    if (isObject(next)) {
      order.push(next)
      const nested = next['components']
      if (Array.isArray(nested)) {
        for (const element of nested) {
          stack.push(element)
        }
      }
    }
  }
  const done = new Map<unknown, unknown>()
  for (const component of order.reverse()) {
    done.set(
      component,
      withMembers(component, {
        components: listInOrder(component['components'], nested => done.get(nested) ?? nested),
      }),
    )
  }
  return done.get(root) ?? root
}

// A list that is not an array is left as it is, to differ where it differs.
function listInOrder(
  list: unknown,
  inOrder: (element: unknown) => unknown,
): unknown {
  if (!Array.isArray(list)) {
    return list
  }
  if (!list.length) {
    return undefined
  }
  const elements: unknown[] = list
  return elements
    .map(element => {
      const ordered = inOrder(element)
      return { ordered, text: canonicalJson(ordered) }
    })
    .sort((x, y) => compareCodeUnits(x.text, y.text))
    .map(({ ordered }) => ordered)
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

function isObject(value: unknown): value is Readonly<Record<string, unknown>> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function firstDifference(a: unknown, b: unknown): string | undefined {
  const stack: { a: unknown; b: unknown; at: string }[] = [{ a, b, at: '' }]
  for (let next = stack.pop(); next; next = stack.pop()) {
    const { at } = next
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
        if (!Object.hasOwn(next.a, name) || !Object.hasOwn(next.b, name)) {
          return `${at}/${pointerToken(name)}`
        }
        stack.push({ a: next.a[name], b: next.b[name], at: `${at}/${pointerToken(name)}` })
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
