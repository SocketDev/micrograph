import { MicroSBOMStore } from '../src/store/store.js'

const store = new MicroSBOMStore((id: string) => id)
const pkg = store.add({ kind: 'package', id: 'p' })
const dependency = store.add({ kind: 'dependency', package: pkg })
const member = store.add({ kind: 'member', key: 'app' })
store.add({ kind: 'dependency', package: pkg, unresolved: true })
store.add({ kind: 'dependency', package: pkg, unresolved: true, dependsOn: [dependency] })
store.add({ kind: 'dependency', package: pkg, unresolved: true, incomplete: true })
store.add({ kind: 'dependency', member, dependsOn: [dependency] })
store.add({ kind: 'dependency', member, unresolved: true, incomplete: true, dependsOn: [dependency] })
store.add({ kind: 'dependencyGroup', name: 'main', unresolved: true, incomplete: true })

store.add({ kind: 'dependency', package: pkg, incomplete: true }) // error TS2345
store.add({ kind: 'dependency', member, incomplete: true }) // error TS2345
store.add({ kind: 'dependencyGroup', name: 'main', incomplete: true }) // error TS2345
store.add({ kind: 'dependency', package: pkg, unresolved: false }) // error TS2322
store.add({ kind: 'dependency', subject: pkg }) // error TS2353
store.add({ kind: 'dependency', member, package: pkg }) // error TS2322
store.add({ kind: 'workspace', root: member }) // error TS2345
store.add({ kind: 'member' }) // error TS2345
store.add({ kind: 'package', id: 1 }) // error TS2322
store.add({ kind: 'replacement', from: dependency }) // error TS2345
store.add({ kind: 'version', id: 'p' }) // error TS2322
