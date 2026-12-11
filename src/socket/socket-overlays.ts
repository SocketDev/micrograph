import { defineMicroSBOMRegistry } from '../overlay/overlay-registry.js'
import {
  MAVEN_SCOPE_VALUES,
  SOCKET_OVERLAY_SPECS,
} from './socket-overlays.generated.js'

import type { MicroSBOMRegistry } from '../overlay/overlay-registry.js'
import type {
  MavenScope,
  SocketOverlayValues,
} from './socket-overlays.generated.js'

export type {
  MavenScope,
  SocketOverlayValues,
} from './socket-overlays.generated.js'
export { SOCKET_OVERLAY_SPECS }

export const SOCKET_OVERLAYS: MicroSBOMRegistry<SocketOverlayValues> =
  defineMicroSBOMRegistry(SOCKET_OVERLAY_SPECS)

export const MAVEN_SCOPES: readonly MavenScope[] = MAVEN_SCOPE_VALUES

/** The overlays marking packages Socket has no data for, for a query engine's unresolved overlays. */
export const SOCKET_UNRESOLVED_OVERLAYS: readonly (keyof SocketOverlayValues)[] = ['socket.unknown']
