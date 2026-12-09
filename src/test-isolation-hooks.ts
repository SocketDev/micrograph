import { readFileSync } from 'node:fs'
import { registerHooks, stripTypeScriptTypes } from 'node:module'
import { fileURLToPath } from 'node:url'

// A worker runs the sources as they are, so `./x.js` is read from `./x.ts`.
registerHooks({
  resolve(specifier, context, next) {
    const parent = context.parentURL
    if (
      parent?.endsWith('.ts') &&
      specifier.startsWith('.') &&
      specifier.endsWith('.js')
    ) {
      return next(`${specifier.slice(0, -'.js'.length)}.ts`, context)
    }
    return next(specifier, context)
  },
  load(url, context, next) {
    if (!url.endsWith('.ts')) {
      return next(url, context)
    }
    const source = readFileSync(fileURLToPath(url), 'utf8')
    return {
      format: 'module',
      source: stripTypeScriptTypes(source, {
        mode: 'transform',
        sourceUrl: url,
      }),
      shortCircuit: true,
    }
  },
})
