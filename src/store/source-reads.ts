import type { MicroSBOMStore } from './store.js'

// Reads in progress, by store: a read's check of the store runs before it
// commits, so two reads of one source must not both pass it.
const reading = new WeakMap<object, Set<string>>()

// The sources of the producers each store holds, as far as `scanned`; only a
// failed load drops nodes, and it counts a reset.
type Sources = { resets: number; scanned: number; readonly keys: Set<string> }
const held = new WeakMap<object, Sources>()

function keyOf(tool: string, source: string | undefined): string {
  return JSON.stringify([tool, source ?? null])
}

/** Runs `read` unless the store holds, or is reading, a producer of `tool` with `source`. */
export async function readOncePerSource<P, T>(
  store: MicroSBOMStore<P>,
  tool: string,
  source: string | undefined,
  refusal: () => Error,
  read: () => Promise<T>,
): Promise<T> {
  const key = keyOf(tool, source)
  const reads = reading.get(store) ?? new Set<string>()
  reading.set(store, reads)
  if (reads.has(key) || sourcesOf(store).has(key)) {
    throw refusal()
  }
  reads.add(key)
  try {
    return await read()
  } finally {
    reads.delete(key)
  }
}

function sourcesOf<P>(store: MicroSBOMStore<P>): ReadonlySet<string> {
  let sources = held.get(store)
  if (sources === undefined || sources.resets !== store.resets || sources.scanned > store.size) {
    sources = { resets: store.resets, scanned: 0, keys: new Set() }
    held.set(store, sources)
  }
  for (; sources.scanned < store.size; sources.scanned++) {
    if (store.kindOf(sources.scanned) === 'producer') {
      const stored = store.readStored(sources.scanned)
      if (stored.kind === 'producer') {
        sources.keys.add(keyOf(stored.tool, stored.source))
      }
    }
  }
  return sources.keys
}
