import { richSBOMRole, richSBOMSlot } from '../src/format/document.js'
import { forEachRichSBOMSubject } from '../src/overlay/subject-index.js'

import type { GraphSubjectGraph } from '../src/overlay/subject-index.js'

declare const graph: GraphSubjectGraph

richSBOMSlot('dependency', 'dependsOn')
richSBOMRole('dependency', 'subject')
void forEachRichSBOMSubject(graph, 'use', () => {})

richSBOMSlot('dependency', 'member') // error TS2345
richSBOMSlot('package', 'id') // error TS2345
richSBOMSlot('dependencies', 'dependsOn') // error TS2345
richSBOMRole('dependency', 'package') // error TS2345
richSBOMRole('workspace', 'dependsOn') // error TS2345
void forEachRichSBOMSubject(graph, 'dependency', () => {}) // error TS2345
