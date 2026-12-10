import { defineRichSBOMRegistry } from '../overlay/overlay-registry.js'

import type { RichSBOMRegistry } from '../overlay/overlay-registry.js'

export type MavenScope = 'compile' | 'provided' | 'runtime' | 'test' | 'system'

export const MAVEN_SCOPES: readonly MavenScope[] = [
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

function isMavenScope(value: unknown): value is MavenScope {
  return MAVEN_SCOPES.some(scope => scope === value)
}

function isTrue(value: unknown): value is true {
  return value === true
}

export const SOCKET_OVERLAYS: RichSBOMRegistry<SocketOverlayValues> =
  defineRichSBOMRegistry({
    'maven.scope': {
      subject: 'use',
      repeatable: false,
      isValue: isMavenScope,
    },
    'socket.dev': { subject: 'use', repeatable: false, isValue: isTrue },
    'socket.tooling': { subject: 'use', repeatable: false, isValue: isTrue },
    'socket.unknown': {
      subject: 'package',
      repeatable: false,
      isValue: isTrue,
    },
  })
