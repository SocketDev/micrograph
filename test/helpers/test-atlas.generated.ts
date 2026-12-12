// Generated from test-atlas-spec.json by `pnpm run generate`.

import type { GraphRecordReader } from '../../src/graph/graph-records.js'

export type AtlasKind =
  | 'place'
  | 'stop'
  | 'detour'
  | 'route'
  | 'region'
  | 'map'

export const ATLAS_KIND_NAMES: readonly AtlasKind[] = [
  'place',
  'stop',
  'detour',
  'route',
  'region',
  'map',
]

export type AtlasPlace = {
  c: string
}

export type AtlasVisitStop = {
  p: number
  n?: number[]
  u?: never
  r?: never
}

export type AtlasTransferStop = {
  r: number
  n?: number[]
  u?: never
  p?: never
}

export type AtlasUnmappedStop = {
  p: number
  u: true
  n?: never
  r?: never
}

export type AtlasStop =
  | AtlasVisitStop
  | AtlasTransferStop
  | AtlasUnmappedStop

export type AtlasDetour = {
  s: number
  t: number
}

export type AtlasRoute = {
  l: string
  s?: number[]
  d?: number[]
}

export type AtlasRegion = {
  n: string
  r?: number[]
}

export type AtlasMap = {
  t: string
  r: number[]
}

export type AtlasNode =
  | AtlasPlace
  | AtlasStop
  | AtlasDetour
  | AtlasRoute
  | AtlasRegion
  | AtlasMap

export type AtlasDeclaration = {
  n: string
  s?: string
  r?: true
  h?: true
  v: unknown
  u?: number[]
}

export type AtlasChunk = {
  n: string
  d?: number
  v: unknown
}

export type AtlasOverlayRecord = {
  n: string
  d?: number
  s: number[]
  u: number
} & (
  | { v: unknown[] | number; c: string | number; l?: number[] | number }
  | { a: number[] | number; e: unknown[] | number }
  | { e: unknown[] | number }
  | { a: number[] | number; v: unknown[] | number; c: string | number }
)

export type Atlas = {
  spec: 'atlas'
  version: 1
  p?: AtlasPlace[]
  s?: AtlasStop[]
  d?: AtlasDetour[]
  r?: AtlasRoute[]
  e?: AtlasRegion[]
  m?: AtlasMap[]
  l?: AtlasDeclaration[]
  c?: AtlasChunk[]
  n?: AtlasOverlayRecord[]
}

export type AtlasNodeInput<P> =
  | { of: 'place'; code: string }
  | { of: 'stop'; place: number; next?: number[]; unmapped?: never; region?: never }
  | { of: 'stop'; region: number; next?: number[]; unmapped?: never; place?: never }
  | { of: 'stop'; place: number; unmapped: true; next?: never; region?: never }
  | { of: 'detour'; skip: number; take: number }
  | { of: 'route'; label: string; starts?: number[]; detours?: number[] }
  | { of: 'region'; name: string; routes?: number[] }
  | { of: 'map'; title: string; regions: number[] }

export type AtlasSlotNames = {
  place: never
  stop: 'place' | 'next'
  detour: 'skip' | 'take'
  route: 'starts' | 'detours'
  region: 'routes'
  map: 'regions'
}

export type AtlasRoles = {
  place: never
  stop: 'at' | 'next'
  detour: 'skip' | 'take'
  route: 'starts' | 'detours'
  region: 'routes'
  map: 'regions'
}

export type AtlasSubjectKind =
  | 'map'
  | 'region'
  | 'route'
  | 'leg'
  | 'place'

export const ATLAS_SUBJECT_KINDS: readonly AtlasSubjectKind[] = [
  'map',
  'region',
  'route',
  'leg',
  'place',
]

export function atlasNodeInputOf(
  read: GraphRecordReader,
): AtlasNodeInput<string> {
  switch (read.kind) {
    case 'place': {
      return {
        of: 'place',
        code: read.string(0),
      }
    }
    case 'stop':
      switch (read.form) {
        case 'visit': {
          return {
            of: 'stop',
            place: read.one(0),
            next: read.list(1),
          }
        }
        case 'transfer': {
          return {
            of: 'stop',
            region: read.one(0),
            next: read.list(1),
          }
        }
        case 'unmapped': {
          return {
            of: 'stop',
            place: read.one(0),
            unmapped: true,
          }
        }
      }
      break
    case 'detour': {
      return {
        of: 'detour',
        skip: read.one(0),
        take: read.one(1),
      }
    }
    case 'route': {
      return {
        of: 'route',
        label: read.string(0),
        starts: read.list(0),
        detours: read.list(1),
      }
    }
    case 'region': {
      return {
        of: 'region',
        name: read.string(0),
        routes: read.list(0),
      }
    }
    case 'map': {
      return {
        of: 'map',
        title: read.string(0),
        regions: read.list(0),
      }
    }
  }
  throw new Error(`No Atlas record of kind ${read.kind} and form ${read.form}`)
}

export function atlasNodeWithHost<P, Q>(
  node: AtlasNodeInput<P>,
  host: (value: P) => Q,
): AtlasNodeInput<Q> {
  return node
}
