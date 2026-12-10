import { defineGraphOverlayRegistry } from '../overlay/overlay-registry.js'
import {
  MAVEN_SCOPE_VALUES,
  SOCKET_OVERLAY_SPECS,
} from './socket-overlays.generated.js'

import type { GraphOverlayRegistry } from '../overlay/overlay-registry.js'
import type {
  MavenScope,
  SocketOverlayValues,
} from './socket-overlays.generated.js'

export type {
  MavenScope,
  SocketOverlayValues,
} from './socket-overlays.generated.js'
export { SOCKET_OVERLAY_SPECS }

export const SOCKET_OVERLAYS: GraphOverlayRegistry<SocketOverlayValues> =
  defineGraphOverlayRegistry(SOCKET_OVERLAY_SPECS)

export const MAVEN_SCOPES: readonly MavenScope[] = MAVEN_SCOPE_VALUES
