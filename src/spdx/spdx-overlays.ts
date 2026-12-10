import { defineRichSBOMRegistry } from '../overlay/overlay-registry.js'
import { SPDX_OVERLAY_SPECS } from './spdx-overlays.generated.js'

import type { RichSBOMRegistry } from '../overlay/overlay-registry.js'
import type { SPDXOverlayValues } from './spdx-overlays.generated.js'

export type { SPDXOverlayValues } from './spdx-overlays.generated.js'
export { SPDX_OVERLAY_SPECS }

export const SPDX_OVERLAYS: RichSBOMRegistry<SPDXOverlayValues> =
  defineRichSBOMRegistry(SPDX_OVERLAY_SPECS)
