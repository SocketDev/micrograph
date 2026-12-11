import { isJsonValue } from '../util/canonical-json.js'
import { EVERY_LIST_UNORDERED, unorderedDifference, unorderedDigest } from '../util/unordered-json.js'

// Lists are unordered and an empty list is absent; the pointer indexes lists in canonical order.
export function spdxDifference(a: unknown, b: unknown): string | undefined {
  if (!isJsonValue(a) || !isJsonValue(b)) {
    throw new TypeError('A document holds a value JSON cannot')
  }
  return unorderedDifference(a, b, EVERY_LIST_UNORDERED)
}

/** A document's `run`: its digest as equivalence reads it. */
export function spdxRun(doc: unknown): string {
  if (!isJsonValue(doc)) {
    throw new TypeError('A document holds a value JSON cannot')
  }
  return unorderedDigest(doc, EVERY_LIST_UNORDERED)
}
