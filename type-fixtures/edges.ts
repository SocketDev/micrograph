import { factsSBOMRole, factsSBOMSlot } from '../src/format/document.js'
import { forEachFactsSBOMSubject } from '../src/overlay/subject-index.js'

import type { GraphSubjectGraph } from '../src/overlay/subject-index.js'

declare const graph: GraphSubjectGraph

factsSBOMSlot('dependency', 'dependsOn')
factsSBOMRole('dependency', 'subject')
void forEachFactsSBOMSubject(graph, 'use', () => {})

factsSBOMSlot('dependency', 'member') // error TS2345
factsSBOMSlot('package', 'id') // error TS2345
factsSBOMSlot('dependencies', 'dependsOn') // error TS2345
factsSBOMRole('dependency', 'package') // error TS2345
factsSBOMRole('workspace', 'dependsOn') // error TS2345
void forEachFactsSBOMSubject(graph, 'dependency', () => {}) // error TS2345
