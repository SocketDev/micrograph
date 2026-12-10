import { describe, expect, it } from 'vitest'

import { RICH_SBOM_SPEC } from './document.js'
import { compileGraphSpec, compileOverlaySet } from './graph-spec.js'
import richSBOMOverlays from './rich-sbom-overlays.json' with { type: 'json' }
import socketOverlays from './socket-overlays.json' with { type: 'json' }
import { graphTypesSource, overlayTypesSource } from './spec-codegen.js'
import atlasJson from './test-atlas-spec.json' with { type: 'json' }
import atlasOverlays from './test-atlas-overlays.json' with { type: 'json' }

const SUBJECTS = [...RICH_SBOM_SPEC.subjects.keys()]

// `pnpm run generate` rewrites the files.
describe('the generated files', () => {
  it('have the graph spec’s types', async () => {
    await expect(
      graphTypesSource(RICH_SBOM_SPEC, 'rich-sbom-spec.json', {
        prefix: 'RichSBOM',
        subjectKinds: 'RICH_SBOM_SUBJECT_KINDS',
      }),
    ).toMatchFileSnapshot('./rich-sbom.generated.ts')
  })

  it('have the format’s overlays', async () => {
    await expect(
      overlayTypesSource(
        compileOverlaySet(richSBOMOverlays, SUBJECTS),
        'rich-sbom-overlays.json',
        {
          prefix: 'RichSBOM',
          values: 'RichSBOMOverlayValues',
          specs: 'RICH_SBOM_OVERLAY_SPECS',
          subjectKinds: 'RICH_SBOM_SUBJECT_KINDS',
          subjectKindsFrom: './rich-sbom.generated.js',
        },
      ),
    ).toMatchFileSnapshot('./rich-sbom-overlays.generated.ts')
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
          subjectKinds: 'RICH_SBOM_SUBJECT_KINDS',
          subjectKindsFrom: './rich-sbom.generated.js',
        },
      ),
    ).toMatchFileSnapshot('./socket-overlays.generated.ts')
  })

  it('have the types of a spec of another format', async () => {
    await expect(
      graphTypesSource(compileGraphSpec(atlasJson), 'test-atlas-spec.json', {
        prefix: 'Atlas',
        subjectKinds: 'ATLAS_SUBJECT_KINDS',
      }),
    ).toMatchFileSnapshot('./test-atlas.generated.ts')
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
        },
      ),
    ).toMatchFileSnapshot('./test-atlas-overlays.generated.ts')
  })
})
