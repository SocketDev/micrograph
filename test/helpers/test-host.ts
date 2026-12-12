import { isObject } from '../../src/format/document.js'
import {
  MICRO_SBOM_OVERLAYS,
  defineGraphOverlayRegistry,
} from '../../src/overlay/overlay-registry.js'

import type {
  GraphOverlayRegistry,
  MicroSBOMOverlayValues,
} from '../../src/overlay/overlay-registry.js'

export type HostValues = MicroSBOMOverlayValues & {
  'example.advisory': Readonly<Record<string, unknown>>
  'example.affects': Readonly<Record<string, unknown>>
  'example.label': Readonly<Record<string, unknown>>
  'example.note': string
}

function isString(value: unknown): value is string {
  return typeof value === 'string'
}

export const HOST: GraphOverlayRegistry<HostValues> = defineGraphOverlayRegistry({
  ...MICRO_SBOM_OVERLAYS,
  'example.advisory': { shared: true, value: { type: 'json' }, isValue: isObject },
  'example.affects': {
    subject: 'producerPackage',
    repeatable: true,
    value: { type: 'shared', name: 'example.advisory', value: { type: 'json' } },
    isValue: isObject,
  },
  'example.label': {
    subject: 'member',
    repeatable: false,
    value: { type: 'shared', name: 'example.advisory', value: { type: 'json' } },
    isValue: isObject,
  },
  'example.note': { subject: 'use', repeatable: false, value: { type: 'json' }, isValue: isString },
})

