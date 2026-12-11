import { readFileSync } from 'node:fs'

import { fieldsAt } from './test-walk-reference.js'

export const FAILUREACCESS = 'pkg:maven/com.google.guava/failureaccess@1.0.2?type=jar'

/** The first JSON block of `file`'s §10. */
export function example(file: string): string {
  const text = readFileSync(new URL(`../../docs/${file}`, import.meta.url), 'utf8')
  const [, block] = /```json\n(.*?)```/s.exec(text.slice(text.indexOf('## 10. Example'))) ?? []
  return block ?? ''
}

export function dependenciesOf(doc: readonly unknown[]): Map<number, number[]> {
  const named = new Map<number, number[]>()
  for (const at of doc.keys()) {
    const fields = fieldsAt(doc, at)
    if (fields['type'] === 'dependency' && typeof fields['package'] === 'number') {
      named.set(fields['package'], [...(named.get(fields['package']) ?? []), at])
    }
  }
  return named
}
