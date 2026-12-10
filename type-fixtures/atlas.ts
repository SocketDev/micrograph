import { atlasNodeInputOf } from '../src/testing/test-atlas.generated.js'

import type {
  AtlasKind,
  AtlasNode,
  AtlasNodeInput,
  AtlasRoles,
} from '../src/testing/test-atlas.generated.js'

export const records: AtlasNode[] = [
  { is: 'place', code: 'A' },
  { is: 'stop', place: 1, unmapped: true },
  { is: 'stop', region: 4, next: [2] },
  { is: 'map', title: 't', regions: [3] },
]
export const input: AtlasNodeInput<string> = { of: 'route', label: 'main' }
export const role: AtlasRoles['stop'] = 'at'
export const read = atlasNodeInputOf

export const goesOn: AtlasNode = { is: 'stop', place: 1, unmapped: true, next: [2] } // error TS2322
export const untitled: AtlasNode = { is: 'map', regions: [1] } // error TS2322
export const named: AtlasRoles['stop'] = 'place' // error TS2322
export const other: AtlasKind = 'package' // error TS2322
export const wrong: AtlasNodeInput<string> = { of: 'detour', skip: 1 } // error TS2322
