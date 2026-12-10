import type { RichSBOMStore } from './store.js'

// Reads in progress, by store: a read's scan of the store runs before it
// commits, so two reads of one source must not both pass it.
const reading = new WeakMap<object, Set<string>>()

/** Runs `read` unless the store holds, or is reading, a producer of `tool` with `source`. */
export async function readOncePerSource<P, T>(
  store: RichSBOMStore<P>,
  tool: string,
  source: string | undefined,
  refusal: () => Error,
  read: () => Promise<T>,
): Promise<T> {
  const key = JSON.stringify([tool, source ?? null])
  const reads = reading.get(store) ?? new Set<string>()
  reading.set(store, reads)
  if (reads.has(key) || holdsProducer(store, tool, source)) {
    throw refusal()
  }
  reads.add(key)
  try {
    return await read()
  } finally {
    reads.delete(key)
  }
}

function holdsProducer<P>(store: RichSBOMStore<P>, tool: string, source: string | undefined): boolean {
  for (let node = 0; node < store.size; node++) {
    if (store.kindOf(node) !== 'producer') {
      continue
    }
    const stored = store.readStored(node)
    if (stored.kind === 'producer' && stored.tool === tool && stored.source === source) {
      return true
    }
  }
  return false
}
