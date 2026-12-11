import { canonicalJson, canonicalJsonKnowing } from '../util/canonical-json.js'

// A value is not changed once held or read, so an object's text is kept for
// as long as what holds or reads it.
export class GraphValueTexts {
  private readonly texts = new WeakMap<object, string>()

  readonly known = (value: object): string | undefined => this.texts.get(value)

  readonly text = (value: unknown): string => {
    if (typeof value !== 'object' || value === null) {
      return canonicalJson(value)
    }
    let text = this.texts.get(value)
    if (text === undefined) {
      text = canonicalJsonKnowing(value, this.known)
      this.texts.set(value, text)
    }
    return text
  }

  // A repeatable subject's values are read again, their list only once.
  readonly listText = (value: unknown): string => {
    if (!Array.isArray(value)) {
      return this.text(value)
    }
    const elements: unknown[] = value
    return `[${Array.from(elements, this.text).join(',')}]`
  }

  keep(value: object, text: string): void {
    this.texts.set(value, text)
  }
}
