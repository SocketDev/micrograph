import { IntColumn } from './int-column.js'

// What makes two ids equal is the caller's.
export class IdTable {
  private ids = new Int32Array(1 << 10).fill(-1)
  private hashes = new Int32Array(1 << 10)
  private count = 0

  find(hash: number, matches: (id: number) => boolean): number | undefined {
    const mask = this.ids.length - 1
    for (let slot = hash & mask; ; slot = (slot + 1) & mask) {
      const id = this.ids[slot] ?? -1
      if (id < 0) {
        return undefined
      }
      if (this.hashes[slot] === (hash | 0) && matches(id)) {
        return id
      }
    }
  }

  insert(id: number, hash: number): void {
    if ((this.count + 1) * 2 > this.ids.length) {
      const { ids, hashes } = this
      this.ids = new Int32Array(ids.length * 2).fill(-1)
      this.hashes = new Int32Array(ids.length * 2)
      this.count = 0
      for (const [slot, entry] of ids.entries()) {
        if (entry >= 0) {
          this.place(entry, hashes[slot] ?? 0)
        }
      }
    }
    this.place(id, hash)
  }

  remove(id: number, hash: number): void {
    const mask = this.ids.length - 1
    let gap = hash & mask
    while (this.ids[gap] !== id) {
      if ((this.ids[gap] ?? -1) < 0) {
        return
      }
      gap = (gap + 1) & mask
    }
    // Backward-shift deletion keeps every entry reachable from its home slot.
    for (let slot = (gap + 1) & mask; ; slot = (slot + 1) & mask) {
      const entry = this.ids[slot] ?? -1
      if (entry < 0) {
        break
      }
      const home = (this.hashes[slot] ?? 0) & mask
      if (((slot - home) & mask) >= ((slot - gap) & mask)) {
        this.ids[gap] = entry
        this.hashes[gap] = this.hashes[slot] ?? 0
        gap = slot
      }
    }
    this.ids[gap] = -1
    this.count--
  }

  private place(id: number, hash: number): void {
    const mask = this.ids.length - 1
    let slot = hash & mask
    while ((this.ids[slot] ?? -1) >= 0) {
      slot = (slot + 1) & mask
    }
    this.ids[slot] = id
    this.hashes[slot] = hash
    this.count++
  }
}

// A random seed per table keeps a document from choosing its entries'
// slots.
export function hashSeed(): number {
  return crypto.getRandomValues(new Uint32Array(1))[0] ?? 0
}

export function hashInt(hash: number, value: number): number {
  return Math.imul(hash ^ value, 0x01000193)
}

export function finishHash(hash: number): number {
  hash = Math.imul(hash ^ (hash >>> 16), 0x85ebca6b)
  hash = Math.imul(hash ^ (hash >>> 13), 0xc2b2ae35)
  return (hash ^ (hash >>> 16)) >>> 0
}

export class FixedListIndex {
  private readonly pool = new IntColumn()
  private readonly table = new IdTable()
  private readonly seed = hashSeed()
  size = 0

  constructor(readonly width: number) {}

  private hash(list: ArrayLike<number>): number {
    let hash = this.seed
    for (let at = 0; at < this.width; at++) {
      hash = hashInt(hash, list[at] ?? 0)
    }
    return finishHash(hash)
  }

  private equalAt(id: number, list: ArrayLike<number>): boolean {
    const pool = this.pool.values
    const from = id * this.width
    for (let at = 0; at < this.width; at++) {
      if (pool[from + at] !== list[at]) {
        return false
      }
    }
    return true
  }

  /** -1 when `list` is not held. */
  find(list: ArrayLike<number>): number {
    return list.length === this.width ? this.lookUp(list, this.hash(list)) : -1
  }

  /** A list not held yet takes the next id, `size` before it. */
  intern(list: ArrayLike<number>): number {
    if (list.length !== this.width) {
      throw new Error(`A list of ${list.length} where ${this.width} fit`)
    }
    const hash = this.hash(list)
    const found = this.lookUp(list, hash)
    if (found >= 0) {
      return found
    }
    for (let at = 0; at < this.width; at++) {
      this.pool.push(list[at] ?? 0)
    }
    const id = this.size++
    this.table.insert(id, hash)
    return id
  }

  private lookUp(list: ArrayLike<number>, hash: number): number {
    return this.table.find(hash, id => this.equalAt(id, list)) ?? -1
  }

  truncate(size: number): void {
    if (size < 0 || size > this.size) {
      throw new Error(`No lists to ${size}`)
    }
    for (let id = this.size - 1; id >= size; id--) {
      this.table.remove(id, this.hash(this.view(id)))
    }
    this.pool.truncate(size * this.width)
    this.size = size
  }

  at(id: number, index: number): number {
    if (index < 0 || index >= this.width) {
      throw new Error(`No entry ${index} in lists of ${this.width}`)
    }
    return this.pool.at(id * this.width + index)
  }

  list(id: number): number[] {
    return Array.from(this.view(id))
  }

  view(id: number): Int32Array {
    return this.pool.view(id * this.width, (id + 1) * this.width)
  }
}

export function hashInts(list: ArrayLike<number>): number {
  let h = 0x811c9dc5
  for (let at = 0; at < list.length; at++) {
    h = Math.imul(h ^ (list[at] ?? 0), 0x01000193)
  }
  return h >>> 0
}

export function equalInts(a: ArrayLike<number>, b: ArrayLike<number>): boolean {
  if (a.length !== b.length) {
    return false
  }
  for (let at = 0; at < a.length; at++) {
    if (a[at] !== b[at]) {
      return false
    }
  }
  return true
}

export class IntListIndex {
  private pool = new Int32Array(1 << 12)
  private used = 0
  private readonly starts: number[] = []
  private readonly ends: number[] = []
  private readonly table = new IdTable()

  get size(): number {
    return this.ends.length
  }

  at(id: number): Int32Array {
    const start = this.starts[id]
    const end = this.ends[id]
    if (start === undefined || end === undefined) {
      throw new Error(`No list ${id}`)
    }
    return this.pool.subarray(start, end)
  }

  intern(list: Int32Array): number {
    const hash = hashInts(list)
    const found = this.table.find(hash, id => equalInts(this.at(id), list))
    if (found !== undefined) {
      return found
    }
    const added = this.add(list)
    this.table.insert(added, hash)
    return added
  }

  // Numbered apart from any alike list: intern never finds it.
  add(list: Int32Array): number {
    this.starts.push(this.write(list))
    this.ends.push(this.used)
    return this.ends.length - 1
  }

  replace(id: number, list: Int32Array): void {
    this.starts[id] = this.write(list)
    this.ends[id] = this.used
  }

  private write(list: Int32Array): number {
    if (this.used + list.length > this.pool.length) {
      const pool = new Int32Array(
        Math.max(this.pool.length * 2, this.used + list.length),
      )
      pool.set(this.pool.subarray(0, this.used))
      this.pool = pool
    }
    const start = this.used
    this.pool.set(list, start)
    this.used += list.length
    return start
  }
}
