// Generated from test-atlas-spec.json by `pnpm run generate`.

import type { GraphRecordReader } from './graph-records.js'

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
  is: 'place'
  code: string
}

export type AtlasVisitStop = {
  is: 'stop'
  place: number
  next?: number[]
  unmapped?: never
}

export type AtlasTransferStop = {
  is: 'stop'
  region: number
  next?: number[]
  unmapped?: never
}

export type AtlasUnmappedStop = {
  is: 'stop'
  place: number
  unmapped: true
  next?: never
}

export type AtlasStop =
  | AtlasVisitStop
  | AtlasTransferStop
  | AtlasUnmappedStop

export type AtlasDetour = {
  is: 'detour'
  skip: number
  take: number
}

export type AtlasRoute = {
  is: 'route'
  label: string
  starts?: number[]
  detours?: number[]
}

export type AtlasRegion = {
  is: 'region'
  name: string
  routes?: number[]
}

export type AtlasMap = {
  is: 'map'
  title: string
  regions: number[]
}

export type AtlasNode =
  | AtlasPlace
  | AtlasStop
  | AtlasDetour
  | AtlasRoute
  | AtlasRegion
  | AtlasMap

export type AtlasNodeInput<P> =
  | { kind: 'place'; code: string }
  | { kind: 'stop'; place: number; next?: number[]; unmapped?: never }
  | { kind: 'stop'; region: number; next?: number[]; unmapped?: never }
  | { kind: 'stop'; place: number; unmapped: true; next?: never }
  | { kind: 'detour'; skip: number; take: number }
  | { kind: 'route'; label: string; starts?: number[]; detours?: number[] }
  | { kind: 'region'; name: string; routes?: number[] }
  | { kind: 'map'; title: string; regions: number[] }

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
        kind: 'place',
        code: read.string(0),
      }
    }
    case 'stop':
      switch (read.form) {
        case 'visit': {
          return {
            kind: 'stop',
            place: read.one(0),
            next: read.list(1),
          }
        }
        case 'transfer': {
          return {
            kind: 'stop',
            region: read.one(0),
            next: read.list(1),
          }
        }
        case 'unmapped': {
          return {
            kind: 'stop',
            place: read.one(0),
            unmapped: true,
          }
        }
      }
      break
    case 'detour': {
      return {
        kind: 'detour',
        skip: read.one(0),
        take: read.one(1),
      }
    }
    case 'route': {
      return {
        kind: 'route',
        label: read.string(0),
        starts: read.list(0),
        detours: read.list(1),
      }
    }
    case 'region': {
      return {
        kind: 'region',
        name: read.string(0),
        routes: read.list(0),
      }
    }
    case 'map': {
      return {
        kind: 'map',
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
