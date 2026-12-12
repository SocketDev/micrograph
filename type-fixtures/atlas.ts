import { atlasNodeInputOf } from '../test/helpers/test-atlas.generated.js'

import type {
  AtlasKind,
  AtlasMap,
  AtlasNode,
  AtlasNodeInput,
  AtlasRoles,
  AtlasStop,
} from '../test/helpers/test-atlas.generated.js'

export const records: AtlasNode[] = [
  { c: 'A' },
  { p: 0, u: true },
  { r: 0, n: [0] },
  { t: 't', r: [0] },
]
export const input: AtlasNodeInput<string> = { of: 'route', label: 'main' }
export const role: AtlasRoles['stop'] = 'at'
export const read = atlasNodeInputOf

export const goesOn: AtlasStop = { p: 0, u: true, n: [1] } // error TS2322
export const untitled: AtlasMap = { r: [0] } // error TS2741
export const named: AtlasRoles['stop'] = 'place' // error TS2322
export const other: AtlasKind = 'package' // error TS2322
export const wrong: AtlasNodeInput<string> = { of: 'detour', skip: 1 } // error TS2322
