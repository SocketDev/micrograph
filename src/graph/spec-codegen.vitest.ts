import { describe, expect, it } from 'vitest'

import { MICRO_SBOM_SPEC } from '../format/document.js'
import { compileGraphSpec, compileOverlaySet } from './graph-spec.js'
import microSBOMOverlays from '../overlay/micro-sbom-overlays.json' with { type: 'json' }
import socketOverlays from '../socket/socket-overlays.json' with { type: 'json' }
import cycloneDXOverlays from '../cyclonedx/cyclonedx-overlays.json' with { type: 'json' }
import spdxOverlays from '../spdx/spdx-overlays.json' with { type: 'json' }
import { graphTypesSource, overlayTypesSource } from './spec-codegen.js'
import atlasJson from '../testing/test-atlas-spec.json' with { type: 'json' }
import atlasOverlays from '../testing/test-atlas-overlays.json' with { type: 'json' }

const SUBJECTS = [...MICRO_SBOM_SPEC.subjects.keys()]

// `pnpm run generate` rewrites the files.
describe('the generated files', () => {
  it('have the graph spec’s types', async () => {
    await expect(
      graphTypesSource(MICRO_SBOM_SPEC, 'micro-sbom-spec.json', {
        prefix: 'MicroSBOM',
        subjectKinds: 'MICRO_SBOM_SUBJECT_KINDS',
        folder: 'format',
      }),
    ).toMatchFileSnapshot('../format/micro-sbom.generated.ts')
  })

  it('have MicroSBOM’s overlays', async () => {
    await expect(
      overlayTypesSource(
        compileOverlaySet(microSBOMOverlays, SUBJECTS),
        'micro-sbom-overlays.json',
        {
          prefix: 'MicroSBOM',
          values: 'MicroSBOMOverlayValues',
          specs: 'MICRO_SBOM_OVERLAY_SPECS',
          subjectKinds: 'MICRO_SBOM_SUBJECT_KINDS',
          subjectKindsFrom: '../format/micro-sbom.generated.js',
          folder: 'overlay',
        },
      ),
    ).toMatchFileSnapshot('../overlay/micro-sbom-overlays.generated.ts')
  })

  it('have the overlays several hosts exchange', async () => {
    await expect(
      overlayTypesSource(
        compileOverlaySet(socketOverlays, SUBJECTS),
        'socket-overlays.json',
        {
          prefix: '',
          values: 'SocketOverlayValues',
          specs: 'SOCKET_OVERLAY_SPECS',
          subjectKinds: 'MICRO_SBOM_SUBJECT_KINDS',
          subjectKindsFrom: '../format/micro-sbom.generated.js',
          folder: 'socket',
        },
      ),
    ).toMatchFileSnapshot('../socket/socket-overlays.generated.ts')
  })

  it('have the CycloneDX overlays', async () => {
    await expect(
      overlayTypesSource(
        compileOverlaySet(cycloneDXOverlays, SUBJECTS),
        'cyclonedx-overlays.json',
        {
          prefix: 'CycloneDX',
          values: 'CycloneDXOverlayValues',
          specs: 'CYCLONEDX_OVERLAY_SPECS',
          subjectKinds: 'MICRO_SBOM_SUBJECT_KINDS',
          subjectKindsFrom: '../format/micro-sbom.generated.js',
          folder: 'cyclonedx',
        },
      ),
    ).toMatchFileSnapshot('../cyclonedx/cyclonedx-overlays.generated.ts')
  })

  it('have the SPDX overlays', async () => {
    await expect(
      overlayTypesSource(
        compileOverlaySet(spdxOverlays, SUBJECTS),
        'spdx-overlays.json',
        {
          prefix: 'SPDX',
          values: 'SPDXOverlayValues',
          specs: 'SPDX_OVERLAY_SPECS',
          subjectKinds: 'MICRO_SBOM_SUBJECT_KINDS',
          subjectKindsFrom: '../format/micro-sbom.generated.js',
          folder: 'spdx',
        },
      ),
    ).toMatchFileSnapshot('../spdx/spdx-overlays.generated.ts')
  })

  it('have the types of a spec of another format', async () => {
    await expect(
      graphTypesSource(compileGraphSpec(atlasJson), 'test-atlas-spec.json', {
        prefix: 'Atlas',
        subjectKinds: 'ATLAS_SUBJECT_KINDS',
        folder: 'testing',
      }),
    ).toMatchFileSnapshot('../testing/test-atlas.generated.ts')
  })

  it('have the overlays of a spec of another format', async () => {
    await expect(
      overlayTypesSource(
        compileOverlaySet(atlasOverlays, [
          ...compileGraphSpec(atlasJson).subjects.keys(),
        ]),
        'test-atlas-overlays.json',
        {
          prefix: 'Atlas',
          values: 'AtlasOverlayValues',
          specs: 'ATLAS_OVERLAY_SPECS',
          subjectKinds: 'ATLAS_SUBJECT_KINDS',
          subjectKindsFrom: './test-atlas.generated.js',
          folder: 'testing',
        },
      ),
    ).toMatchFileSnapshot('../testing/test-atlas-overlays.generated.ts')
  })
})
