import { describe, expect, it } from 'vitest'

import { corpusLines, field, text } from '../testing/test-corpus.js'
import { lockfileDeclaredOf, lockfileEncoding, lockfileFormProblems, lockfileMembersOf } from '../testing/test-lockfile.js'

describe('the lockfile corpus', () => {
  it.for(corpusLines('format/lockfile.jsonl'))('encodes a case', async (line, { expect }) => {
    const flags = field(line, 'flags')
    if (typeof flags !== 'number') {
      throw new Error(`${text(line, 'name')} has no flags`)
    }
    expect(await lockfileEncoding(flags, lockfileMembersOf(line)), text(line, 'name')).toEqual(field(line, 'expected'))
  })

  it.for(corpusLines('format/lockfile-form.jsonl'))('checks lockfile form', async (line, { expect }) => {
    const problems = await lockfileFormProblems(field(line, 'document'), lockfileDeclaredOf(line))
    expect(problems, text(line, 'name')).toEqual(field(line, 'expected'))
  })
})
