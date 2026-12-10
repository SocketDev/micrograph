// Generated from test-atlas-overlays.json by `pnpm run generate`.

import { compileOverlaySet, graphOverlayCheck } from '../graph/graph-spec.js'
import { ATLAS_SUBJECT_KINDS } from './test-atlas.generated.js'
import json from './test-atlas-overlays.json' with { type: 'json' }

import type { GraphOverlaySpec } from '../overlay/overlay-registry.js'

export type AtlasSeason =
  | 'summer'
  | 'winter'

export const ATLAS_SEASON_VALUES: readonly AtlasSeason[] = [
  'summer',
  'winter',
]

export type AtlasOverlayValues = {
  'atlas.scenic': true
  'atlas.toll': number
  'atlas.open': AtlasSeason
  'atlas.closed': true
}

const SET = compileOverlaySet(json, ATLAS_SUBJECT_KINDS)

const IS_ATLAS_SCENIC = graphOverlayCheck(SET, 'atlas.scenic')
const IS_ATLAS_TOLL = graphOverlayCheck(SET, 'atlas.toll')
const IS_ATLAS_OPEN = graphOverlayCheck(SET, 'atlas.open')
const IS_ATLAS_CLOSED = graphOverlayCheck(SET, 'atlas.closed')

export const ATLAS_OVERLAY_SPECS: {
  readonly 'atlas.scenic': GraphOverlaySpec<AtlasOverlayValues['atlas.scenic']> & {
    readonly subject: 'route'
  }
  readonly 'atlas.toll': GraphOverlaySpec<AtlasOverlayValues['atlas.toll']> & {
    readonly subject: 'leg'
  }
  readonly 'atlas.open': GraphOverlaySpec<AtlasOverlayValues['atlas.open']> & {
    readonly subject: 'region'
  }
  readonly 'atlas.closed': GraphOverlaySpec<AtlasOverlayValues['atlas.closed']> & {
    readonly subject: 'place'
  }
} = {
  'atlas.scenic': {
    subject: 'route',
    repeatable: false,
    written: true,
    isValue: (value: unknown): value is AtlasOverlayValues['atlas.scenic'] =>
      IS_ATLAS_SCENIC(value),
  },
  'atlas.toll': {
    subject: 'leg',
    repeatable: false,
    written: true,
    isValue: (value: unknown): value is AtlasOverlayValues['atlas.toll'] =>
      IS_ATLAS_TOLL(value),
  },
  'atlas.open': {
    subject: 'region',
    repeatable: true,
    written: true,
    isValue: (value: unknown): value is AtlasOverlayValues['atlas.open'] =>
      IS_ATLAS_OPEN(value),
  },
  'atlas.closed': {
    subject: 'place',
    repeatable: false,
    written: true,
    isValue: (value: unknown): value is AtlasOverlayValues['atlas.closed'] =>
      IS_ATLAS_CLOSED(value),
  },
}
