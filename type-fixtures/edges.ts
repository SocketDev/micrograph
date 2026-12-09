import { richSBOMRole, richSBOMSlot } from '../src/document.js'
import { forEachRichSBOMSubject } from '../src/subject-index.js'

import type { RichSBOMSubjectGraph } from '../src/subject-index.js'

declare const graph: RichSBOMSubjectGraph

richSBOMSlot('dependency', 'dependsOn')
richSBOMRole('dependency', 'subject')
void forEachRichSBOMSubject(graph, 'use', () => {})

richSBOMSlot('dependency', 'member') // error TS2345
richSBOMSlot('package', 'id') // error TS2345
richSBOMSlot('dependencies', 'dependsOn') // error TS2345
richSBOMRole('dependency', 'package') // error TS2345
richSBOMRole('workspace', 'dependsOn') // error TS2345
void forEachRichSBOMSubject(graph, 'dependency', () => {}) // error TS2345
