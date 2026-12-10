import { readFileSync } from 'node:fs'

import { Ajv } from 'ajv'
import formats from 'ajv-formats'

import type { ErrorObject, SchemaObject } from 'ajv'

function isSchema(value: unknown): value is SchemaObject {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function schema(name: string): SchemaObject {
  const json: unknown = JSON.parse(
    readFileSync(new URL(`./schemas/cyclonedx-1.6/${name}`, import.meta.url), 'utf8'),
  )
  if (!isSchema(json)) {
    throw new Error(`${name} is not a schema`)
  }
  return json
}

const ajv = new Ajv({ strict: false, allErrors: true })
formats.default(ajv)
// ajv-formats cannot check these, so a value of either fails rather than passing unchecked.
ajv.addFormat('idn-email', () => false)
ajv.addFormat('iri-reference', () => false)
ajv.addSchema([schema('spdx.schema.json'), schema('jsf-0.82.schema.json')])
const validate = ajv.compile(schema('bom-1.6.schema.json'))

/** The errors the official CycloneDX 1.6 schema finds in `bom`. */
export function cycloneDX16Errors(bom: unknown): ErrorObject[] {
  return validate(bom) ? [] : (validate.errors ?? [])
}
