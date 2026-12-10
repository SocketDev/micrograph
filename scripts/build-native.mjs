import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdirSync, rmSync } from 'node:fs'
import { join } from 'node:path'

const LIBRARIES = { darwin: 'libmicrograph_node.dylib', linux: 'libmicrograph_node.so' }

const library = LIBRARIES[process.platform]
if (!library) {
  throw new Error(`No native build for ${process.platform}`)
}
execFileSync('cargo', ['build', '--locked', '--release', '-p', 'micrograph-node'], { stdio: 'inherit' })
// macOS keeps a signed library's signature by file, so it refuses one overwritten in place.
mkdirSync('target', { recursive: true })
rmSync('target/micrograph-native.node', { force: true })
copyFileSync(join(process.env['CARGO_TARGET_DIR'] ?? 'target', 'release', library), 'target/micrograph-native.node')
