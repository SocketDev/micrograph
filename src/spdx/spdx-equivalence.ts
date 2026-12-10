import { isJsonValue } from '../util/canonical-json.js'
import { firstDifference } from '../util/json-difference.js'
import { rankUnordered } from '../util/unordered-json.js'

// Lists are unordered and an empty list is absent; the pointer indexes lists in canonical order.
export function spdxDifference(a: unknown, b: unknown): string | undefined {
  if (!isJsonValue(a) || !isJsonValue(b)) {
    throw new TypeError('A document holds a value JSON cannot')
  }
  const [x, y] = rankUnordered([a, b])
  if (!x || !y || x.rank === y.rank) {
    return undefined
  }
  return firstDifference(x.value, y.value) ?? ''
}
