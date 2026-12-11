import atlasJson from './test-atlas-spec.json' with { type: 'json' }
import { GraphBuilder } from '../graph/graph-builder.js'
import { compileGraphSpec } from '../graph/graph-spec.js'
import { GraphDocumentStore } from '../graph/graph-store.js'
import { GraphRecordError } from '../graph/graph-validate.js'
import { GraphOverlays } from '../overlay/overlay.js'
import { defineGraphOverlayRegistry } from '../overlay/overlay-registry.js'
import { ATLAS_OVERLAY_SPECS } from './test-atlas-overlays.generated.js'
import { ATLAS_KIND_NAMES, atlasNodeInputOf } from './test-atlas.generated.js'

import type { GraphSpec } from '../graph/graph-spec.js'
import type { GraphOverlayDeclaration } from '../overlay/overlay-registry.js'
import type { AtlasOverlayValues } from './test-atlas-overlays.generated.js'
import type { AtlasNodeInput } from './test-atlas.generated.js'

export const ATLAS = compileGraphSpec(atlasJson)

export const FAR_STEPS = 300
export const WIDE_STEPS = 20

function reachAfter(steps: number) {
  const path = ['regions', 'routes', 'starts', ...Array.from({ length: steps }, () => 'next')]
  return [{ block: 'map' }, { reach: { roots: [path], step: 'next', collect: [['reached', 'at']], kind: 'place' } }]
}

/** The atlas with places reached after a long and after a branching run of stops. */
export const ATLAS_REACH = compileGraphSpec({
  ...atlasJson,
  subjects: { ...atlasJson.subjects, farPlace: reachAfter(FAR_STEPS), widePlace: reachAfter(WIDE_STEPS) },
})
/** The atlas with hops, whose stop kind is at two levels. */
export const ATLAS_HOPS = compileGraphSpec({
  ...atlasJson,
  subjects: { ...atlasJson.subjects, hop: [{ block: 'stop' }, { slot: 'next' }] },
})
export const ATLAS_HEADER = { is: 'atlas-header', spec: 'atlas', version: 1 }
export const ATLAS_OVERLAYS = defineGraphOverlayRegistry(ATLAS_OVERLAY_SPECS)
export const ATLAS_BUILT_INS: ReadonlyMap<string, GraphOverlayDeclaration<unknown>> = new Map()

export type AtlasOverlays = GraphOverlays<GraphDocumentStore, AtlasOverlayValues>

/** A builder of atlas nodes, under the atlas spec or one extending it. */
export function atlasStore(spec: GraphSpec = ATLAS) {
  return new GraphBuilder(
    {
      spec,
      kinds: ATLAS_KIND_NAMES,
      inputOf: atlasNodeInputOf,
      refuse: (rule, message) => new GraphRecordError(rule, message),
    },
    (node: AtlasNodeInput<string>) => node,
  )
}

// Region north has routes main and alt from A through B, alt detouring at
// B to C, past which nothing is mapped. Region south's route transfers into
// north, then reaches D.
export function atlas(): unknown[] {
  return [
    ATLAS_HEADER,
    { is: 'place', code: 'A' },
    { is: 'place', code: 'B' },
    { is: 'place', code: 'C' },
    { is: 'place', code: 'D' },
    { is: 'stop', place: 3, unmapped: true },
    { is: 'stop', place: 4 },
    { is: 'stop', place: 2, next: [6] },
    { is: 'stop', place: 1, next: [7] },
    { is: 'stop', region: 14, next: [6] },
    { is: 'detour', skip: 7, take: 5 },
    { is: 'route', label: 'main', starts: [8] },
    { is: 'route', label: 'alt', starts: [8], detours: [10] },
    { is: 'route', label: 'main', starts: [9] },
    { is: 'region', name: 'north', routes: [11, 12] },
    { is: 'region', name: 'south', routes: [13] },
    { is: 'map', title: 't', regions: [14, 15] },
  ]
}

export function atlasRandom(seed: number): (below: number) => number {
  let state = seed
  return below => {
    state = (state + 0x6d2b79f5) | 0
    let mixed = Math.imul(state ^ (state >>> 15), 1 | state)
    mixed ^= mixed + Math.imul(mixed ^ (mixed >>> 7), 61 | mixed)
    return ((mixed ^ (mixed >>> 14)) >>> 0) % below
  }
}

// Random walks with detours. With cycles unless `ordered`, which writes a
// document: each record names only earlier ones, and a map reaches all.
export function randomAtlas(seed: number, ordered = false): unknown[] {
  const random = atlasRandom(seed)
  const doc: unknown[] = [ATLAS_HEADER]
  const places = 4
  for (let at = 0; at < places; at++) {
    doc.push({ is: 'place', code: `p${at}` })
  }
  const firstStop = doc.length
  const stops = 12 + random(12)
  for (let at = 0; at < stops; at++) {
    const next = new Set<number>(ordered && at ? [firstStop + at - 1] : [])
    const reach = ordered ? at : stops
    for (let edge = reach ? random(4) : 0; edge > 0; edge--) {
      next.add(firstStop + random(reach))
    }
    doc.push({
      is: 'stop',
      place: 1 + (ordered && at < places ? at : random(places)),
      ...(next.size ? { next: [...next].sort((a, b) => a - b) } : {}),
    })
  }
  const firstDetour = doc.length
  for (let at = 0; at < 4; at++) {
    doc.push({
      is: 'detour',
      skip: firstStop + 2 * at,
      take: firstStop + 2 * at + 1 + random(stops - 2 * at - 1),
    })
  }
  const firstRoute = doc.length
  const routes = 6
  for (let at = 0; at < routes; at++) {
    const detours = new Set<number>(ordered && at < 4 ? [firstDetour + at] : [])
    for (let pick = ordered ? 0 : random(3); pick > 0; pick--) {
      detours.add(firstDetour + random(4))
    }
    doc.push({
      is: 'route',
      label: `r${at}`,
      starts: [firstStop + (ordered && !at ? stops - 1 : random(stops))],
      ...(detours.size ? { detours: [...detours].sort((a, b) => a - b) } : {}),
    })
  }
  const region = doc.push({
    is: 'region',
    name: 'all',
    routes: Array.from({ length: routes }, (_, at) => firstRoute + at),
  })
  doc.push({ is: 'map', title: 't', regions: [region - 1] })
  return doc
}

/** Overlays the host set on `doc`, written into it and read back. */
export async function atlasOverlaid(
  doc: readonly unknown[],
  set: (overlays: AtlasOverlays) => void,
): Promise<{ written: unknown[]; overlays: AtlasOverlays }> {
  const overlays = new GraphOverlays(await GraphDocumentStore.read(ATLAS, doc), ATLAS_OVERLAYS, ATLAS_BUILT_INS)
  set(overlays)
  const written = await overlays.document()
  return {
    written,
    overlays: await GraphOverlays.read(await GraphDocumentStore.read(ATLAS, written), written, ATLAS_OVERLAYS, ATLAS_BUILT_INS),
  }
}
