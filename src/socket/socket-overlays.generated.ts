// Generated from socket-overlays.json by `pnpm run generate`.

import {
  compileOverlaySet,
  graphOverlayCheck,
  graphOverlayType,
} from '../graph/graph-spec.js'
import { MICRO_SBOM_SUBJECT_KINDS } from '../format/micro-sbom.generated.js'
import json from './socket-overlays.json' with { type: 'json' }

import type { GraphOverlaySpec } from '../overlay/overlay-registry.js'

export type MavenScope =
  | 'compile'
  | 'provided'
  | 'runtime'
  | 'test'
  | 'system'

export const MAVEN_SCOPE_VALUES: readonly MavenScope[] = [
  'compile',
  'provided',
  'runtime',
  'test',
  'system',
]

export type SocketOverlayValues = {
  'maven.scope': MavenScope
  'socket.dev': true
  'socket.tooling': true
  'socket.unknown': true
}

const SET = compileOverlaySet(json, MICRO_SBOM_SUBJECT_KINDS)

const IS_MAVEN_SCOPE = graphOverlayCheck(SET, 'maven.scope')
const IS_SOCKET_DEV = graphOverlayCheck(SET, 'socket.dev')
const IS_SOCKET_TOOLING = graphOverlayCheck(SET, 'socket.tooling')
const IS_SOCKET_UNKNOWN = graphOverlayCheck(SET, 'socket.unknown')


export const SOCKET_OVERLAY_SPECS: {
  readonly 'maven.scope': GraphOverlaySpec<SocketOverlayValues['maven.scope']> & {
    readonly subject: 'use'
  }
  readonly 'socket.dev': GraphOverlaySpec<SocketOverlayValues['socket.dev']> & {
    readonly subject: 'use'
  }
  readonly 'socket.tooling': GraphOverlaySpec<SocketOverlayValues['socket.tooling']> & {
    readonly subject: 'use'
  }
  readonly 'socket.unknown': GraphOverlaySpec<SocketOverlayValues['socket.unknown']> & {
    readonly subject: 'package'
  }
} = {
  'maven.scope': {
    subject: 'use',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'maven.scope'),
    isValue: (value: unknown): value is SocketOverlayValues['maven.scope'] =>
      IS_MAVEN_SCOPE(value),
  },
  'socket.dev': {
    subject: 'use',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'socket.dev'),
    isValue: (value: unknown): value is SocketOverlayValues['socket.dev'] =>
      IS_SOCKET_DEV(value),
  },
  'socket.tooling': {
    subject: 'use',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'socket.tooling'),
    isValue: (value: unknown): value is SocketOverlayValues['socket.tooling'] =>
      IS_SOCKET_TOOLING(value),
  },
  'socket.unknown': {
    subject: 'package',
    repeatable: false,
    written: true,
    value: graphOverlayType(SET, 'socket.unknown'),
    isValue: (value: unknown): value is SocketOverlayValues['socket.unknown'] =>
      IS_SOCKET_UNKNOWN(value),
  },
}
