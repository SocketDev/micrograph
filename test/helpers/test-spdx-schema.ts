import { readFileSync } from 'node:fs'

import { Ajv2019 } from 'ajv/dist/2019.js'
import formats from 'ajv-formats'

import type { ErrorObject, SchemaObject } from 'ajv'

function isSchema(value: unknown): value is SchemaObject {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

const json: unknown = JSON.parse(
  readFileSync(new URL('./schemas/spdx-2.3/spdx-schema.json', import.meta.url), 'utf8'),
)
if (!isSchema(json)) {
  throw new Error('spdx-schema.json is not a schema')
}
const ajv = new Ajv2019({ strict: false, allErrors: true })
formats.default(ajv)
const validate = ajv.compile(json)

export function spdx23Errors(doc: unknown): ErrorObject[] {
  return validate(doc) ? [] : (validate.errors ?? [])
}
