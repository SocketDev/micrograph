import { beforeAll, describe, expect, it } from 'vitest'

import { sky, startLightning, storm, strike } from './server.js'

import type { Storm } from './server.js'

let found: Storm

beforeAll(async () => {
  found = await storm(7)
})

describe('lightning', () => {
  it('generates the same valid sky from one seed', () => {
    expect(sky(7).text).toBe(found.sky.text)
    expect(sky(8).text).not.toBe(found.sky.text)
    expect(new Set(found.sky.shades).size).toBe(40)
    expect(found.sky.blocks.bolts).toBe(40 * found.sky.tops.length)
  })

  it('strikes from the top cell to the ground along each shade', async () => {
    const column = 20
    const struck = await strike(found, column, 24)
    const ground = new Set(found.sky.ground)
    const top = found.sky.tops[column]
    expect(struck.top).toBe(`0.${column}`)
    expect(struck.bolts).toHaveLength(24)
    for (const bolt of struck.bolts) {
      expect(bolt.ok).toBe(true)
      expect(bolt.main[0]).toBe(top)
      expect(ground.has(bolt.main.at(-1) ?? -1)).toBe(true)
      expect(bolt.nodes).toBeGreaterThanOrEqual(bolt.main.length)
      for (const branch of bolt.branches) {
        expect(bolt.main).toContain(branch[0])
      }
    }
    expect(new Set(struck.bolts.map(bolt => bolt.main.join())).size).toBeGreaterThan(1)
    expect(struck.nodes).toBeGreaterThanOrEqual(Math.max(...struck.bolts.map(bolt => bolt.nodes)))
  })

  it('serves the page, the sky and strikes', async () => {
    const server = await startLightning(found)
    try {
      expect((await fetch(server.url)).status).toBe(200)
      const start: unknown = await (await fetch(new URL('api/start', server.url))).json()
      expect(start).toMatchObject({ shades: 40, tops: found.sky.tops })
      const struck = await fetch(new URL('api/strike?column=3&shades=20', server.url))
      expect(struck.status).toBe(200)
      expect((await fetch(new URL('api/strike?column=64&shades=20', server.url))).status).toBe(400)
      expect((await fetch(new URL('api/strike?column=3&shades=99', server.url))).status).toBe(400)
    } finally {
      await server.close()
    }
  })
})
