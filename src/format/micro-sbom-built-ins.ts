import { CYCLONEDX_OVERLAYS } from '../cyclonedx/cyclonedx-overlays.js'
import {
  MICRO_SBOM_OVERLAYS,
  graphOverlaySpecs,
} from '../overlay/overlay-registry.js'
import { SPDX_OVERLAYS } from '../spdx/spdx-overlays.js'

import type { GraphOverlayDeclaration } from '../overlay/overlay-registry.js'

/** The overlays the spec and its modules define (§8 Registry): every reader has them, undeclared. */
export const MICRO_SBOM_BUILT_INS: ReadonlyMap<
  string,
  GraphOverlayDeclaration<unknown>
> = new Map([
  ...graphOverlaySpecs(MICRO_SBOM_OVERLAYS),
  ...graphOverlaySpecs(CYCLONEDX_OVERLAYS),
  ...graphOverlaySpecs(SPDX_OVERLAYS),
])
