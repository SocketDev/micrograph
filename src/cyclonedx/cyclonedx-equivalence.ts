import { isJsonValue } from '../util/canonical-json.js'
import { unorderedDifference, unorderedDigest } from '../util/unordered-json.js'

import type { ListOrder } from '../util/unordered-json.js'

type State = 'bom' | 'metadata' | 'component' | 'components' | 'dependencies' | 'entry' | 'dependsOn' | 'ordered'

const MEMBER: Partial<Record<State, Partial<Record<string, State>>>> = {
  bom: { metadata: 'metadata', components: 'components', dependencies: 'dependencies' },
  metadata: { component: 'component' },
  component: { components: 'components' },
  entry: { dependsOn: 'dependsOn' },
}

const ITEM: Partial<Record<State, State>> = {
  components: 'component',
  dependencies: 'entry',
}

const INVENTORY: ListOrder<State> = {
  root: 'bom',
  member: (state, name) => MEMBER[state]?.[name] ?? 'ordered',
  item: state => ITEM[state] ?? 'ordered',
  unordered: state => state === 'components' || state === 'dependencies' || state === 'dependsOn',
}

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
  return unorderedDifference(a, b, INVENTORY)
}

/** A BOM's `run`: its digest as equivalence reads it. */
export function cycloneDXRun(bom: unknown): string {
  if (!isJsonValue(bom)) {
    throw new TypeError('A BOM holds a value JSON cannot')
  }
  return unorderedDigest(bom, INVENTORY)
}
