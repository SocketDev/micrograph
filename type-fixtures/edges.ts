import { microSBOMRole, microSBOMSlot } from '../src/format/document.js'
import { forEachMicroSBOMSubject } from '../src/overlay/subject-index.js'

import type { GraphSubjectGraph } from '../src/overlay/subject-index.js'

declare const graph: GraphSubjectGraph

microSBOMSlot('dependency', 'dependsOn')
microSBOMRole('dependency', 'subject')
void forEachMicroSBOMSubject(graph, 'use', () => {})

microSBOMSlot('dependency', 'member') // error TS2345
microSBOMSlot('package', 'id') // error TS2345
microSBOMSlot('dependencies', 'dependsOn') // error TS2345
microSBOMRole('dependency', 'package') // error TS2345
microSBOMRole('workspace', 'dependsOn') // error TS2345
void forEachMicroSBOMSubject(graph, 'dependency', () => {}) // error TS2345
