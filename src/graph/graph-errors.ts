export class GraphRecordError extends Error {
  constructor(
    readonly rule: string,
    message: string,
  ) {
    super(message)
  }
}

/** A document's text that is not I-JSON (RFC 7493). */
export class GraphTextError extends Error {}

// An engine refusal's first line is `<kind>:<rule>`; `other` reads the
// kinds other than `record` and `text`.
export function engineError(
  error: unknown,
  refuse: (rule: string, message: string) => Error,
  other: (kind: string, rule: string | undefined, message: string) => Error | undefined = () => undefined,
): unknown {
  if (!(error instanceof Error)) {
    return error
  }
  const split = error.message.indexOf('\n')
  if (split < 0) {
    return error
  }
  const [kind = '', rule] = error.message.slice(0, split).split(':')
  const message = error.message.slice(split + 1)
  if (kind === 'record' && rule !== undefined) {
    return refuse(rule, message)
  }
  if (kind === 'text') {
    return new GraphTextError(message)
  }
  return other(kind, rule, message) ?? new Error(message)
}
