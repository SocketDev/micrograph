import { isJsonValue } from '../util/canonical-json.js'
import { EVERY_LIST_UNORDERED, unorderedDifference } from '../util/unordered-json.js'

// Lists are unordered and an empty list is absent; the pointer indexes lists in canonical order.
export function spdxDifference(a: unknown, b: unknown): string | undefined {
  if (!isJsonValue(a) || !isJsonValue(b)) {
    throw new TypeError('A document holds a value JSON cannot')
  }
  return unorderedDifference(a, b, EVERY_LIST_UNORDERED)
}
