import { request } from 'node:http'

import { afterAll, beforeAll, describe, expect, it } from 'vitest'

import { validateMicroSBOM } from '@socketsecurity/micrograph/validate'

import { REGISTRY, indexDocument, startExplorer, syntheticDocument } from './server.js'

type Timing = { readonly ok: boolean }

type Overview = {
  readonly development: boolean
  readonly packages: readonly { readonly id: string; readonly devOnly: boolean }[]
  readonly startup: readonly Timing[]
}

type Hover = {
  readonly dependents: readonly number[]
  readonly bringsIn: readonly number[]
  readonly dropped: readonly number[]
  readonly timings: readonly Timing[]
}

type Line = { readonly query?: string; readonly timings?: readonly Timing[] }

type Search = { readonly packages: readonly number[] }

type Written = { readonly digest: string; readonly bytes: number }

type ScanState = { readonly generation: number | null; readonly inputs: readonly unknown[]; readonly written: Written | null }

type Added = { readonly add: { readonly changed: boolean; readonly digest: string }; readonly scan: ScanState }

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null
}

function isTimings(value: unknown): value is Timing[] {
  return Array.isArray(value) && value.every(timing => isRecord(timing) && typeof timing['ok'] === 'boolean')
}

function isNumbers(value: unknown): value is number[] {
  return Array.isArray(value) && value.every(item => typeof item === 'number')
}

function isOverview(value: unknown): value is Overview {
  return (
    isRecord(value) &&
    typeof value['development'] === 'boolean' &&
    Array.isArray(value['packages']) &&
    value['packages'].every(pkg => isRecord(pkg) && typeof pkg['id'] === 'string' && typeof pkg['devOnly'] === 'boolean') &&
    isTimings(value['startup'])
  )
}

function isHover(value: unknown): value is Hover {
  return (
    isRecord(value) &&
    isNumbers(value['dependents']) &&
    isNumbers(value['bringsIn']) &&
    isNumbers(value['dropped']) &&
    isTimings(value['timings'])
  )
}

function isLine(value: unknown): value is Line {
  return (
    isRecord(value) &&
    (value['query'] === undefined || typeof value['query'] === 'string') &&
    (value['timings'] === undefined || isTimings(value['timings']))
  )
}

function isSearch(value: unknown): value is Search {
  return isRecord(value) && isNumbers(value['packages'])
}

function isWritten(value: unknown): value is Written {
  return isRecord(value) && typeof value['digest'] === 'string' && typeof value['bytes'] === 'number'
}

function isScan(value: unknown): value is ScanState {
  return (
    isRecord(value) &&
    (value['generation'] === null || typeof value['generation'] === 'number') &&
    Array.isArray(value['inputs']) &&
    (value['written'] === null || isWritten(value['written']))
  )
}

function isAdded(value: unknown): value is Added {
  return isRecord(value) && isRecord(value['add']) && typeof value['add']['changed'] === 'boolean' && typeof value['add']['digest'] === 'string' && isScan(value['scan'])
}

const encoded = (text: string) => new TextEncoder().encode(text)

describe('interactive example', () => {
  let one = ''
  let two = ''
  let explorer: { url: string; close(): Promise<void> }

  beforeAll(async () => {
    one = await syntheticDocument(7, 1)
    two = await syntheticDocument(8, 1)
    explorer = await startExplorer({ files: [{ name: 'one', bytes: encoded(one) }], maxUpload: 4 * 2 ** 20 })
  })

  afterAll(() => explorer.close())

  const fetched = async (path: string, init?: RequestInit): Promise<Response> => {
    const res = await fetch(new URL(path, explorer.url), init)
    if (!res.ok) {
      throw new Error(`${path}: ${res.status} ${await res.text()}`)
    }
    return res
  }
  const get = async (path: string): Promise<unknown> => (await fetched(path)).json()
  const scan = async (): Promise<ScanState> => {
    const found = await get('/api/scan')
    if (!isScan(found)) {
      throw new Error('No scan state')
    }
    return found
  }
  const add = async (name: string, text: string): Promise<Added> => {
    const found: unknown = await (await fetched(`/api/add?name=${name}`, { method: 'POST', body: text })).json()
    if (!isAdded(found)) {
      throw new Error('No add answer')
    }
    return found
  }
  const clear = () => fetched('/api/clear', { method: 'POST' })

  it('writes a well-formed monorepo of thousands of packages', async () => {
    expect(await validateMicroSBOM(one, REGISTRY)).toEqual([])
    const index = await indexDocument(encoded(one))
    expect(index.packages.length).toBeGreaterThan(1000)
    expect(index.nodes.filter(node => node.kind === 'member').length).toBeGreaterThan(10)
  })

  it('answers every query the page asks', async () => {
    const g = (await scan()).generation
    const overview = await get(`/api/overview?g=${g}`)
    if (!isOverview(overview)) {
      throw new Error('No overview')
    }
    expect(overview.development).toBe(true)
    expect(overview.startup.every(timing => timing.ok)).toBe(true)
    expect(overview.packages.some(pkg => pkg.devOnly)).toBe(true)

    const production = overview.packages.findIndex(pkg => !pkg.devOnly)
    const id = overview.packages[production]?.id
    if (id === undefined) {
      throw new Error('No production package')
    }
    const hover = await get(`/api/hover?p=${production}&g=${g}`)
    if (!isHover(hover)) {
      throw new Error('No hover answer')
    }
    expect(hover.timings.every(timing => timing.ok)).toBe(true)

    const lines = (await (await fetched(`/api/focus?p=${production}&g=${g}`)).text())
      .trim()
      .split('\n')
      .map((line): unknown => JSON.parse(line))
    if (!lines.every(isLine)) {
      throw new Error('A focus line of another shape')
    }
    expect(lines.flatMap(line => (line.query ? [line.query] : []))).toEqual([
      'prodGroups',
      'devGroups',
      'introducedBy',
      'why',
      'dropped',
      'bringsIn',
      'members',
      'directDependents',
      'explain',
    ])
    expect(lines.every(line => line.timings?.every(timing => timing.ok) ?? true)).toBe(true)

    const found = await get(`/api/search?q=${encodeURIComponent(id)}&g=${g}`)
    if (!isSearch(found)) {
      throw new Error('No search answer')
    }
    expect(found.packages).toContain(production)
  })

  it('drops out only packages that the excluded one brings in', async () => {
    let dropping = false
    for (let pkg = 0; pkg < 200 && !dropping; pkg++) {
      const hover = await get(`/api/hover?p=${pkg}`)
      if (!isHover(hover)) {
        throw new Error('No hover answer')
      }
      expect(hover.timings.every(timing => timing.ok)).toBe(true)
      const bringsIn = new Set(hover.bringsIn)
      expect(hover.dropped.filter(node => !bringsIn.has(node))).toEqual([])
      dropping = hover.dropped.length > 0
    }
    expect(dropping).toBe(true)
  })

  it('composes files in any order, and a file added twice changes nothing', async () => {
    await clear()
    expect((await scan()).generation).toBe(null)
    await add('one', one)
    const both = await add('two', two)
    expect(both.add.changed).toBe(true)
    await clear()
    await add('two', two)
    const again = await add('one', one)
    const twice = await add('one', one)
    expect(again.add.digest).toBe(both.add.digest)
    expect(twice.add.changed).toBe(false)
    expect(twice.scan.written?.digest).toBe(both.add.digest)
    expect(twice.scan.inputs).toHaveLength(3)
  })

  it('refuses what is no MicroSBOM, or too large, and keeps what is loaded', async () => {
    const before = await scan()
    const refusals: readonly (readonly [string | Uint8Array, number])[] = [
      ['not json', 400],
      ['{"spec":"cyclonedx"}', 400],
      [new Uint8Array([0xff, 0xfe]), 400],
      [new Uint8Array(4 * 2 ** 20 + 1), 413],
    ]
    for (const [body, status] of refusals) {
      const res = await fetch(new URL('/api/add?name=bad', explorer.url), { method: 'POST', body })
      expect(res.status).toBe(status)
      expect(isRecord(await res.json())).toBe(true)
    }
    expect((await scan()).written?.digest).toBe(before.written?.digest)
  })

  it('answers a stale view with a conflict', async () => {
    const { generation } = await scan()
    await add('two', two)
    await clear()
    await add('one', one)
    expect((await fetch(new URL(`/api/overview?g=${generation}`, explorer.url))).status).toBe(409)
  })

  it('serves a page with no inline script, so a script-src policy can embed it', async () => {
    const page = await (await fetched('/')).text()
    expect(page).not.toMatch(/<script(?![^>]*\bsrc=)[^>]*>/)
    const script = await fetched('/explorer.js')
    expect(script.headers.get('content-type')).toMatch(/^text\/javascript/)
    expect(await script.text()).toContain('refresh()')
  })

  it('refuses unknown packages, cross-site writes and other host names', async () => {
    for (const path of ['/api/hover', '/api/hover?p=99999999', '/api/focus?p=-1']) {
      expect((await fetch(new URL(path, explorer.url))).status).toBe(404)
    }
    const status = (method: string, path: string, headers: Record<string, string>) =>
      new Promise<number | undefined>((resolve, reject) => {
        request(new URL(path, explorer.url), { method, headers }, res => {
          res.resume()
          resolve(res.statusCode)
        })
          .on('error', reject)
          .end()
      })
    expect(await status('GET', '/api/scan', { host: 'rebound.test' })).toBe(403)
    expect(await status('POST', '/api/clear', { 'sec-fetch-site': 'cross-site' })).toBe(403)
    expect((await scan()).generation).not.toBe(null)
  })
})
