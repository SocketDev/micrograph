import { describe, expect, it } from 'vitest'

import { corpusLines, field, text } from '../helpers/test-corpus.js'
import { lockfileDeclaredOf, lockfileEncoding, lockfileFormProblems, lockfileMembersOf } from '../helpers/test-lockfile.js'

function named(path: string) {
  return corpusLines(path).map(line => [text(line, 'name'), line] as const)
}

describe('the lockfile encoder corpus', () => {
  it.each(named('format/lockfile.jsonl'))('%s', async (name, line) => {
    const flags = field(line, 'flags')
    if (typeof flags !== 'number') {
      throw new Error(`${name} has no flags`)
    }
    expect(await lockfileEncoding(flags, lockfileMembersOf(line))).toEqual(field(line, 'expected'))
  })
})

describe('the lockfile form corpus', () => {
  it.each(named('format/lockfile-form.jsonl'))('%s', async (_, line) => {
    expect(await lockfileFormProblems(field(line, 'document'), lockfileDeclaredOf(line))).toEqual(field(line, 'expected'))
  })
})
