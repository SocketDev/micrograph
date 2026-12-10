import { defineRichSBOMRegistry } from '../overlay/overlay-registry.js'
import { CYCLONEDX_OVERLAY_SPECS } from './cyclonedx-overlays.generated.js'

import type { RichSBOMRegistry } from '../overlay/overlay-registry.js'
import type { CycloneDXOverlayValues } from './cyclonedx-overlays.generated.js'

export type {
  CycloneDXComponentScope,
  CycloneDXComponentType,
  CycloneDXOverlayValues,
} from './cyclonedx-overlays.generated.js'
export { CYCLONEDX_OVERLAY_SPECS }

export const CYCLONEDX_OVERLAYS: RichSBOMRegistry<CycloneDXOverlayValues> =
  defineRichSBOMRegistry(CYCLONEDX_OVERLAY_SPECS)

/** A component's members other than `bom-ref` and `components`, in the schema's order. */
export const CYCLONEDX_COMPONENT_MEMBERS = [
  'type',
  'mime-type',
  'supplier',
  'manufacturer',
  'authors',
  'author',
  'publisher',
  'group',
  'name',
  'version',
  'versionRange',
  'isExternal',
  'description',
  'scope',
  'hashes',
  'licenses',
  'copyright',
  'patentAssertions',
  'cpe',
  'purl',
  'omniborId',
  'swhid',
  'swid',
  'modified',
  'pedigree',
  'externalReferences',
  'evidence',
  'releaseNotes',
  'modelCard',
  'data',
  'cryptoProperties',
  'properties',
  'tags',
  'signature',
] as const

export type CycloneDXComponentMember = (typeof CYCLONEDX_COMPONENT_MEMBERS)[number]

export type CycloneDXComponentOverlay = `cyclonedx.${CycloneDXComponentMember}`

export function cycloneDXComponentMember(
  name: string,
): CycloneDXComponentMember | undefined {
  return CYCLONEDX_COMPONENT_MEMBERS.find(member => member === name)
}

export function cycloneDXComponentOverlay(
  member: CycloneDXComponentMember,
): CycloneDXComponentOverlay {
  return `cyclonedx.${member}`
}
