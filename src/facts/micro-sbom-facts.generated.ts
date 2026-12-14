// Generated from crates/micrograph/src/query/facts/micro-sbom.spec.json and the built-in registries; regenerate it rather than edit it.
import { MicroSBOMBuilder } from './builder.js'
import { FactQueries, FactScope } from './query.js'

import type { MicroSBOMDeclarations, MicroSBOMHandleFor, MicroSBOMState, MicroSBOMSubject } from './builder.js'
import type {
  FactBoundSort,
  FactClosureOptions,
  FactDeclared,
  FactDeclaredValue,
  FactSlot,
  FactUnion,
  FactValue,
  FactValueSlot,
  FactVar,
  FactWordSlot,
} from './query.js'

/** The value columns of MicroSBOM's stated predicates, in the writer's form. */
export const MICRO_SBOM_DECLARATIONS = {
  "generatedBy": {"context":[],"value":{"type":"ref","name":"generatedBy","value":{"type":"object","properties":{"name":{"type":"string"},"version":{"type":"string"}},"required":["name"]}}},
  "environment": {"context":["workspace"],"value":{"type":"map","values":{"type":"string"}}},
  "definedAt": {"context":["workspace","word"],"value":{"type":"ref","name":"location","value":{"type":"object","properties":{"file":{"type":"string"},"start":{"type":"natural"},"end":{"type":"natural"},"text":{"type":"string"}},"required":["file"]}}},
  "declaredAt": {"context":["workspace","word","dependency"],"value":{"type":"ref","name":"location","value":{"type":"object","properties":{"file":{"type":"string"},"start":{"type":"natural"},"end":{"type":"natural"},"text":{"type":"string"}},"required":["file"]}}},
  "writtenAt": {"context":["workspace","word","dependency"],"value":{"type":"ref","name":"location","value":{"type":"object","properties":{"file":{"type":"string"},"start":{"type":"natural"},"end":{"type":"natural"},"text":{"type":"string"}},"required":["file"]}}},
  "cyclonedx.bom": {"context":[],"value":{"type":"map","values":{"type":"json"}}},
  "cyclonedx.type": {"context":["word"],"value":{"type":"ref","name":"componentType","value":{"type":"enum","values":["application","framework","library","container","platform","operating-system","device","device-driver","firmware","file","machine-learning-model","data","cryptographic-asset"]}}},
  "cyclonedx.mime-type": {"context":["word"],"value":{"type":"string"}},
  "cyclonedx.supplier": {"context":["word"],"value":{"type":"ref","name":"organizationalEntity","value":{"type":"object","properties":{"bom-ref":{"type":"string"},"name":{"type":"string"},"address":{"type":"ref","name":"postalAddress","value":{"type":"object","properties":{"bom-ref":{"type":"string"},"country":{"type":"string"},"region":{"type":"string"},"locality":{"type":"string"},"postOfficeBoxNumber":{"type":"string"},"postalCode":{"type":"string"},"streetAddress":{"type":"string"}}}},"url":{"type":"list","items":{"type":"string"}},"contact":{"type":"list","items":{"type":"ref","name":"organizationalContact","value":{"type":"object","properties":{"bom-ref":{"type":"string"},"name":{"type":"string"},"email":{"type":"string"},"phone":{"type":"string"}}}}}}}}},
  "cyclonedx.manufacturer": {"context":["word"],"value":{"type":"ref","name":"organizationalEntity","value":{"type":"object","properties":{"bom-ref":{"type":"string"},"name":{"type":"string"},"address":{"type":"ref","name":"postalAddress","value":{"type":"object","properties":{"bom-ref":{"type":"string"},"country":{"type":"string"},"region":{"type":"string"},"locality":{"type":"string"},"postOfficeBoxNumber":{"type":"string"},"postalCode":{"type":"string"},"streetAddress":{"type":"string"}}}},"url":{"type":"list","items":{"type":"string"}},"contact":{"type":"list","items":{"type":"ref","name":"organizationalContact","value":{"type":"object","properties":{"bom-ref":{"type":"string"},"name":{"type":"string"},"email":{"type":"string"},"phone":{"type":"string"}}}}}}}}},
  "cyclonedx.authors": {"context":["word"],"value":{"type":"list","items":{"type":"ref","name":"organizationalContact","value":{"type":"object","properties":{"bom-ref":{"type":"string"},"name":{"type":"string"},"email":{"type":"string"},"phone":{"type":"string"}}}}}},
  "cyclonedx.author": {"context":["word"],"value":{"type":"string"}},
  "cyclonedx.publisher": {"context":["word"],"value":{"type":"string"}},
  "cyclonedx.group": {"context":["word"],"value":{"type":"string"}},
  "cyclonedx.name": {"context":["word"],"value":{"type":"string"}},
  "cyclonedx.version": {"context":["word"],"value":{"type":"string"}},
  "cyclonedx.versionRange": {"context":["word"],"value":{"type":"string"}},
  "cyclonedx.isExternal": {"context":["word"],"value":{"type":"boolean"}},
  "cyclonedx.description": {"context":["word"],"value":{"type":"string"}},
  "cyclonedx.scope": {"context":["word"],"value":{"type":"ref","name":"componentScope","value":{"type":"enum","values":["required","optional","excluded"]}}},
  "cyclonedx.hashes": {"context":["word"],"value":{"type":"list","items":{"type":"ref","name":"hash","value":{"type":"object","properties":{"alg":{"type":"ref","name":"hashAlg","value":{"type":"enum","values":["MD5","SHA-1","SHA-256","SHA-384","SHA-512","SHA3-256","SHA3-384","SHA3-512","BLAKE2b-256","BLAKE2b-384","BLAKE2b-512","BLAKE3","Streebog-256","Streebog-512"]}},"content":{"type":"union","alternatives":{"hex":{"type":"hex"},"string":{"type":"string"}}}},"required":["alg","content"]}}}},
  "cyclonedx.licenses": {"context":["word"],"value":{"type":"json"}},
  "cyclonedx.copyright": {"context":["word"],"value":{"type":"string"}},
  "cyclonedx.patentAssertions": {"context":["word"],"value":{"type":"json"}},
  "cyclonedx.cpe": {"context":["word"],"value":{"type":"string"}},
  "cyclonedx.purl": {"context":["word"],"value":{"type":"string"}},
  "cyclonedx.omniborId": {"context":["word"],"value":{"type":"list","items":{"type":"string"}}},
  "cyclonedx.swhid": {"context":["word"],"value":{"type":"list","items":{"type":"string"}}},
  "cyclonedx.swid": {"context":["word"],"value":{"type":"json"}},
  "cyclonedx.modified": {"context":["word"],"value":{"type":"boolean"}},
  "cyclonedx.pedigree": {"context":["word"],"value":{"type":"json"}},
  "cyclonedx.externalReferences": {"context":["word"],"value":{"type":"list","items":{"type":"ref","name":"externalReference","value":{"type":"object","properties":{"url":{"type":"string"},"comment":{"type":"string"},"type":{"type":"ref","name":"externalReferenceType","value":{"type":"enum","values":["vcs","issue-tracker","website","advisories","bom","mailing-list","social","chat","documentation","support","source-distribution","distribution","distribution-intake","license","build-meta","build-system","release-notes","security-contact","model-card","log","configuration","evidence","formulation","attestation","threat-model","adversary-model","risk-assessment","vulnerability-assertion","exploitability-statement","pentest-report","static-analysis-report","dynamic-analysis-report","runtime-analysis-report","component-analysis-report","maturity-report","certification-report","codified-infrastructure","quality-metrics","poam","electronic-signature","digital-signature","rfc-9116","patent","patent-family","patent-assertion","citation","other"]}},"hashes":{"type":"list","items":{"type":"ref","name":"hash","value":{"type":"object","properties":{"alg":{"type":"ref","name":"hashAlg","value":{"type":"enum","values":["MD5","SHA-1","SHA-256","SHA-384","SHA-512","SHA3-256","SHA3-384","SHA3-512","BLAKE2b-256","BLAKE2b-384","BLAKE2b-512","BLAKE3","Streebog-256","Streebog-512"]}},"content":{"type":"union","alternatives":{"hex":{"type":"hex"},"string":{"type":"string"}}}},"required":["alg","content"]}}},"properties":{"type":"list","items":{"type":"ref","name":"property","value":{"type":"object","properties":{"name":{"type":"string"},"value":{"type":"string"}}}}}},"required":["url","type"]}}}},
  "cyclonedx.evidence": {"context":["word"],"value":{"type":"json"}},
  "cyclonedx.releaseNotes": {"context":["word"],"value":{"type":"json"}},
  "cyclonedx.modelCard": {"context":["word"],"value":{"type":"json"}},
  "cyclonedx.data": {"context":["word"],"value":{"type":"json"}},
  "cyclonedx.cryptoProperties": {"context":["word"],"value":{"type":"json"}},
  "cyclonedx.properties": {"context":["word"],"value":{"type":"list","items":{"type":"ref","name":"property","value":{"type":"object","properties":{"name":{"type":"string"},"value":{"type":"string"}}}}}},
  "cyclonedx.tags": {"context":["word"],"value":{"type":"list","items":{"type":"string"}}},
  "cyclonedx.signature": {"context":["word"],"value":{"type":"json"}},
  "cyclonedx.purlIsRef": {"context":["word"],"value":{"type":"true"}},
  "cyclonedx.parent": {"context":["word"],"value":{"type":"string"}},
  "cyclonedx.dependencies": {"context":["word"],"value":{"type":"list","items":{"type":"object","properties":{"dependsOn":{"type":"list","items":{"type":"string"},"minItems":1},"provides":{"type":"list","items":{"type":"string"}}}},"minItems":1}},
  "spdx.document": {"context":[],"value":{"type":"map","values":{"type":"json"}}},
  "spdx.relationships": {"context":[],"value":{"type":"list","items":{"type":"json"}}},
  "spdx.annotations": {"context":["word"],"value":{"type":"json"}},
  "spdx.attributionTexts": {"context":["word"],"value":{"type":"list","items":{"type":"string"}}},
  "spdx.builtDate": {"context":["word"],"value":{"type":"string"}},
  "spdx.checksums": {"context":["word"],"value":{"type":"json"}},
  "spdx.comment": {"context":["word"],"value":{"type":"string"}},
  "spdx.copyrightText": {"context":["word"],"value":{"type":"string"}},
  "spdx.description": {"context":["word"],"value":{"type":"string"}},
  "spdx.downloadLocation": {"context":["word"],"value":{"type":"string"}},
  "spdx.externalRefs": {"context":["word"],"value":{"type":"json"}},
  "spdx.filesAnalyzed": {"context":["word"],"value":{"type":"boolean"}},
  "spdx.hasFiles": {"context":["word"],"value":{"type":"list","items":{"type":"string"}}},
  "spdx.homepage": {"context":["word"],"value":{"type":"string"}},
  "spdx.licenseComments": {"context":["word"],"value":{"type":"string"}},
  "spdx.licenseConcluded": {"context":["word"],"value":{"type":"string"}},
  "spdx.licenseDeclared": {"context":["word"],"value":{"type":"string"}},
  "spdx.licenseInfoFromFiles": {"context":["word"],"value":{"type":"list","items":{"type":"string"}}},
  "spdx.name": {"context":["word"],"value":{"type":"string"}},
  "spdx.originator": {"context":["word"],"value":{"type":"string"}},
  "spdx.packageFileName": {"context":["word"],"value":{"type":"string"}},
  "spdx.packageVerificationCode": {"context":["word"],"value":{"type":"json"}},
  "spdx.primaryPackagePurpose": {"context":["word"],"value":{"type":"ref","name":"primaryPackagePurpose","value":{"type":"enum","values":["OTHER","INSTALL","ARCHIVE","FIRMWARE","APPLICATION","FRAMEWORK","LIBRARY","CONTAINER","SOURCE","DEVICE","OPERATING-SYSTEM","FILE"]}}},
  "spdx.releaseDate": {"context":["word"],"value":{"type":"string"}},
  "spdx.sourceInfo": {"context":["word"],"value":{"type":"string"}},
  "spdx.summary": {"context":["word"],"value":{"type":"string"}},
  "spdx.supplier": {"context":["word"],"value":{"type":"string"}},
  "spdx.validUntilDate": {"context":["word"],"value":{"type":"string"}},
  "spdx.versionInfo": {"context":["word"],"value":{"type":"string"}},
  "spdx.dependencies": {"context":["word"],"value":{"type":"list","items":{"type":"json"}}},
} as const satisfies MicroSBOMDeclarations

/** MicroSBOM's sorts, walks and domain, as its queries read them. */
export type MicroSBOMShape = {
  readonly sorts: 'dependency' | 'group' | 'workspace'
  readonly walks: { readonly group: 'group'; readonly unreached: 'workspace' }
  readonly walk: 'group'
  readonly sources: readonly [FactVar<'workspace'>, FactVar<'word'>, FactVar<'group'>]
}

/** A `match`'s patterns over MicroSBOM's predicates, walks and closures. */
export class MicroSBOMScope extends FactScope {
  readonly walk = {
    group: (source?: FactSlot<'group'>, node?: FactSlot<'dependency'>): readonly [FactVar<'group'>, FactVar<'dependency'>] =>
      this.walked('group', [this.term('group', source), this.term('dependency', node)] as const),
    unreached: (source?: FactSlot<'workspace'>, node?: FactSlot<'dependency'>): readonly [FactVar<'workspace'>, FactVar<'dependency'>] =>
      this.walked('unreached', [this.term('workspace', source), this.term('dependency', node)] as const),
  }

  get closure() {
    return {
      dependsOn: (from?: FactSlot<'dependency'>, to?: FactSlot<'dependency'>, options: FactClosureOptions = {}): readonly [FactVar<'dependency'>, FactVar<'dependency'>] =>
        this.closed('dependsOn', [this.term('dependency', from), this.term('dependency', to)] as const, options),
    }
  }

  /** `package(dependency, packageTerm)`, identifying. */
  package(dependency?: FactSlot<'dependency'>, packageTerm?: FactWordSlot): readonly [FactVar<'dependency'>, FactVar<'word'>] {
    return this.defined('package', [this.term('dependency', dependency), this.word(packageTerm)] as const)
  }

  /** `module(dependency, key)`, identifying. */
  module(dependency?: FactSlot<'dependency'>, key?: FactWordSlot): readonly [FactVar<'dependency'>, FactVar<'word'>] {
    return this.defined('module', [this.term('dependency', dependency), this.word(key)] as const)
  }

  /** `dependsOn(parent, child)`, identifying. */
  dependsOn(parent?: FactSlot<'dependency'>, child?: FactSlot<'dependency'>): readonly [FactVar<'dependency'>, FactVar<'dependency'>] {
    return this.defined('dependsOn', [this.term('dependency', parent), this.term('dependency', child)] as const)
  }

  /** `name(group, name)`, identifying. */
  name(group?: FactSlot<'group'>, name?: FactWordSlot): readonly [FactVar<'group'>, FactVar<'word'>] {
    return this.defined('name', [this.term('group', group), this.word(name)] as const)
  }

  /** `direct(group, dependency)`, identifying. */
  direct(group?: FactSlot<'group'>, dependency?: FactSlot<'dependency'>): readonly [FactVar<'group'>, FactVar<'dependency'>] {
    return this.defined('direct', [this.term('group', group), this.term('dependency', dependency)] as const)
  }

  /** `replaced(group, from, to)`, identifying. */
  replaced(group?: FactSlot<'group'>, from?: FactSlot<'dependency'>, to?: FactSlot<'dependency'>): readonly [FactVar<'group'>, FactVar<'dependency'>, FactVar<'dependency'>] {
    return this.defined('replaced', [this.term('group', group), this.term('dependency', from), this.term('dependency', to)] as const)
  }

  /** `unresolved(node)`, identifying. */
  unresolved<A0 extends FactSlot<FactUnion<'dependency' | 'group'>> = undefined>(node?: A0): readonly [FactVar<FactBoundSort<FactUnion<'dependency' | 'group'>, A0>>] {
    return this.defined('unresolved', [this.union<'dependency' | 'group', A0>(['dependency', 'group'], node)] as const)
  }

  /** `incomplete(node)`, identifying. */
  incomplete<A0 extends FactSlot<FactUnion<'dependency' | 'group'>> = undefined>(node?: A0): readonly [FactVar<FactBoundSort<FactUnion<'dependency' | 'group'>, A0>>] {
    return this.defined('incomplete', [this.union<'dependency' | 'group', A0>(['dependency', 'group'], node)] as const)
  }

  /** `tool(tool)`, stated. */
  tool(tool?: FactWordSlot): readonly [FactVar<'word'>] & { readonly graph: FactVar<'graph'> } {
    return this.stated('tool', [this.word(tool)] as const)
  }

  /** `source(source)`, stated. */
  source(source?: FactWordSlot): readonly [FactVar<'word'>] & { readonly graph: FactVar<'graph'> } {
    return this.stated('source', [this.word(source)] as const)
  }

  /** `run(run)`, stated. */
  run(run?: FactWordSlot): readonly [FactVar<'word'>] & { readonly graph: FactVar<'graph'> } {
    return this.stated('run', [this.word(run)] as const)
  }

  /** `member(workspace, key)`, stated. */
  member(workspace?: FactSlot<'workspace'>, key?: FactWordSlot): readonly [FactVar<'workspace'>, FactVar<'word'>] & { readonly graph: FactVar<'graph'> } {
    return this.stated('member', [this.term('workspace', workspace), this.word(key)] as const)
  }

  /** `root(workspace, key)`, stated. */
  root(workspace?: FactSlot<'workspace'>, key?: FactWordSlot): readonly [FactVar<'workspace'>, FactVar<'word'>] & { readonly graph: FactVar<'graph'> } {
    return this.stated('root', [this.term('workspace', workspace), this.word(key)] as const)
  }

  /** `memberPackage(workspace, key, packageTerm)`, stated. */
  memberPackage(workspace?: FactSlot<'workspace'>, key?: FactWordSlot, packageTerm?: FactWordSlot): readonly [FactVar<'workspace'>, FactVar<'word'>, FactVar<'word'>] & { readonly graph: FactVar<'graph'> } {
    return this.stated('memberPackage', [this.term('workspace', workspace), this.word(key), this.word(packageTerm)] as const)
  }

  /** `group(workspace, key, group)`, stated. */
  group(workspace?: FactSlot<'workspace'>, key?: FactWordSlot, group?: FactSlot<'group'>): readonly [FactVar<'workspace'>, FactVar<'word'>, FactVar<'group'>] & { readonly graph: FactVar<'graph'> } {
    return this.stated('group', [this.term('workspace', workspace), this.word(key), this.term('group', group)] as const)
  }

  /** `unreached(workspace, dependency)`, stated. */
  unreached(workspace?: FactSlot<'workspace'>, dependency?: FactSlot<'dependency'>): readonly [FactVar<'workspace'>, FactVar<'dependency'>] & { readonly graph: FactVar<'graph'> } {
    return this.stated('unreached', [this.term('workspace', workspace), this.term('dependency', dependency)] as const)
  }

  /** `generatedBy(value)`, stated. */
  generatedBy<E0 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'generatedBy', 0>>(value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'generatedBy', 0>, E0>): readonly [FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'generatedBy', 0>>>] & { readonly graph: FactVar<'graph'> } {
    return this.stated('generatedBy', [this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'generatedBy', 0>>(value)] as const)
  }

  /** `environment(workspace, value)`, stated. */
  environment<E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'environment', 0>>(workspace?: FactSlot<'workspace'>, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'environment', 0>, E1>): readonly [FactVar<'workspace'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'environment', 0>>>] & { readonly graph: FactVar<'graph'> } {
    return this.stated('environment', [this.term('workspace', workspace), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'environment', 0>>(value)] as const)
  }

  /** `definedAt(workspace, key, value)`, stated. */
  definedAt<E2 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'definedAt', 0>>(workspace?: FactSlot<'workspace'>, key?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'definedAt', 0>, E2>): readonly [FactVar<'workspace'>, FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'definedAt', 0>>>] & { readonly graph: FactVar<'graph'> } {
    return this.stated('definedAt', [this.term('workspace', workspace), this.word(key), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'definedAt', 0>>(value)] as const)
  }

  /** `declaredAt(workspace, key, dependency, value)`, stated. */
  declaredAt<E3 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'declaredAt', 0>>(workspace?: FactSlot<'workspace'>, key?: FactWordSlot, dependency?: FactSlot<'dependency'>, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'declaredAt', 0>, E3>): readonly [FactVar<'workspace'>, FactVar<'word'>, FactVar<'dependency'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'declaredAt', 0>>>] & { readonly graph: FactVar<'graph'> } {
    return this.stated('declaredAt', [this.term('workspace', workspace), this.word(key), this.term('dependency', dependency), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'declaredAt', 0>>(value)] as const)
  }

  /** `writtenAt(workspace, key, dependency, value)`, stated. */
  writtenAt<E3 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'writtenAt', 0>>(workspace?: FactSlot<'workspace'>, key?: FactWordSlot, dependency?: FactSlot<'dependency'>, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'writtenAt', 0>, E3>): readonly [FactVar<'workspace'>, FactVar<'word'>, FactVar<'dependency'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'writtenAt', 0>>>] & { readonly graph: FactVar<'graph'> } {
    return this.stated('writtenAt', [this.term('workspace', workspace), this.word(key), this.term('dependency', dependency), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'writtenAt', 0>>(value)] as const)
  }

  readonly cyclonedx = {
    /** `cyclonedx.bom(value)`, stated. */
    bom: <E0 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.bom', 0>>(value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.bom', 0>, E0>): readonly [FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.bom', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.bom', [this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.bom', 0>>(value)] as const),
    /** `cyclonedx.type(word, value)`, stated. */
    type: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.type', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.type', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.type', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.type', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.type', 0>>(value)] as const),
    /** `cyclonedx.mime-type(word, value)`, stated. */
    'mime-type': <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.mime-type', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.mime-type', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.mime-type', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.mime-type', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.mime-type', 0>>(value)] as const),
    /** `cyclonedx.supplier(word, value)`, stated. */
    supplier: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.supplier', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.supplier', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.supplier', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.supplier', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.supplier', 0>>(value)] as const),
    /** `cyclonedx.manufacturer(word, value)`, stated. */
    manufacturer: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.manufacturer', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.manufacturer', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.manufacturer', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.manufacturer', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.manufacturer', 0>>(value)] as const),
    /** `cyclonedx.authors(word, value)`, stated. */
    authors: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.authors', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.authors', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.authors', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.authors', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.authors', 0>>(value)] as const),
    /** `cyclonedx.author(word, value)`, stated. */
    author: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.author', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.author', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.author', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.author', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.author', 0>>(value)] as const),
    /** `cyclonedx.publisher(word, value)`, stated. */
    publisher: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.publisher', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.publisher', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.publisher', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.publisher', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.publisher', 0>>(value)] as const),
    /** `cyclonedx.group(word, value)`, stated. */
    group: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.group', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.group', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.group', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.group', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.group', 0>>(value)] as const),
    /** `cyclonedx.name(word, value)`, stated. */
    name: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.name', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.name', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.name', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.name', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.name', 0>>(value)] as const),
    /** `cyclonedx.version(word, value)`, stated. */
    version: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.version', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.version', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.version', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.version', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.version', 0>>(value)] as const),
    /** `cyclonedx.versionRange(word, value)`, stated. */
    versionRange: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.versionRange', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.versionRange', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.versionRange', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.versionRange', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.versionRange', 0>>(value)] as const),
    /** `cyclonedx.isExternal(word, value)`, stated. */
    isExternal: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.isExternal', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.isExternal', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.isExternal', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.isExternal', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.isExternal', 0>>(value)] as const),
    /** `cyclonedx.description(word, value)`, stated. */
    description: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.description', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.description', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.description', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.description', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.description', 0>>(value)] as const),
    /** `cyclonedx.scope(word, value)`, stated. */
    scope: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.scope', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.scope', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.scope', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.scope', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.scope', 0>>(value)] as const),
    /** `cyclonedx.hashes(word, value)`, stated. */
    hashes: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.hashes', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.hashes', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.hashes', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.hashes', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.hashes', 0>>(value)] as const),
    /** `cyclonedx.licenses(word, value)`, stated. */
    licenses: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.licenses', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.licenses', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.licenses', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.licenses', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.licenses', 0>>(value)] as const),
    /** `cyclonedx.copyright(word, value)`, stated. */
    copyright: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.copyright', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.copyright', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.copyright', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.copyright', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.copyright', 0>>(value)] as const),
    /** `cyclonedx.patentAssertions(word, value)`, stated. */
    patentAssertions: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.patentAssertions', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.patentAssertions', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.patentAssertions', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.patentAssertions', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.patentAssertions', 0>>(value)] as const),
    /** `cyclonedx.cpe(word, value)`, stated. */
    cpe: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.cpe', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.cpe', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.cpe', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.cpe', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.cpe', 0>>(value)] as const),
    /** `cyclonedx.purl(word, value)`, stated. */
    purl: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.purl', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.purl', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.purl', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.purl', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.purl', 0>>(value)] as const),
    /** `cyclonedx.omniborId(word, value)`, stated. */
    omniborId: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.omniborId', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.omniborId', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.omniborId', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.omniborId', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.omniborId', 0>>(value)] as const),
    /** `cyclonedx.swhid(word, value)`, stated. */
    swhid: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.swhid', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.swhid', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.swhid', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.swhid', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.swhid', 0>>(value)] as const),
    /** `cyclonedx.swid(word, value)`, stated. */
    swid: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.swid', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.swid', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.swid', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.swid', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.swid', 0>>(value)] as const),
    /** `cyclonedx.modified(word, value)`, stated. */
    modified: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.modified', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.modified', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.modified', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.modified', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.modified', 0>>(value)] as const),
    /** `cyclonedx.pedigree(word, value)`, stated. */
    pedigree: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.pedigree', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.pedigree', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.pedigree', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.pedigree', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.pedigree', 0>>(value)] as const),
    /** `cyclonedx.externalReferences(word, value)`, stated. */
    externalReferences: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.externalReferences', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.externalReferences', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.externalReferences', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.externalReferences', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.externalReferences', 0>>(value)] as const),
    /** `cyclonedx.evidence(word, value)`, stated. */
    evidence: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.evidence', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.evidence', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.evidence', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.evidence', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.evidence', 0>>(value)] as const),
    /** `cyclonedx.releaseNotes(word, value)`, stated. */
    releaseNotes: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.releaseNotes', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.releaseNotes', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.releaseNotes', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.releaseNotes', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.releaseNotes', 0>>(value)] as const),
    /** `cyclonedx.modelCard(word, value)`, stated. */
    modelCard: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.modelCard', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.modelCard', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.modelCard', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.modelCard', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.modelCard', 0>>(value)] as const),
    /** `cyclonedx.data(word, value)`, stated. */
    data: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.data', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.data', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.data', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.data', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.data', 0>>(value)] as const),
    /** `cyclonedx.cryptoProperties(word, value)`, stated. */
    cryptoProperties: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.cryptoProperties', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.cryptoProperties', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.cryptoProperties', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.cryptoProperties', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.cryptoProperties', 0>>(value)] as const),
    /** `cyclonedx.properties(word, value)`, stated. */
    properties: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.properties', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.properties', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.properties', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.properties', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.properties', 0>>(value)] as const),
    /** `cyclonedx.tags(word, value)`, stated. */
    tags: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.tags', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.tags', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.tags', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.tags', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.tags', 0>>(value)] as const),
    /** `cyclonedx.signature(word, value)`, stated. */
    signature: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.signature', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.signature', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.signature', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.signature', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.signature', 0>>(value)] as const),
    /** `cyclonedx.purlIsRef(word, value)`, stated. */
    purlIsRef: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.purlIsRef', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.purlIsRef', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.purlIsRef', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.purlIsRef', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.purlIsRef', 0>>(value)] as const),
    /** `cyclonedx.parent(word, value)`, stated. */
    parent: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.parent', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.parent', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.parent', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.parent', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.parent', 0>>(value)] as const),
    /** `cyclonedx.dependencies(word, value)`, stated. */
    dependencies: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.dependencies', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.dependencies', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.dependencies', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('cyclonedx.dependencies', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.dependencies', 0>>(value)] as const),
  }

  readonly spdx = {
    /** `spdx.document(value)`, stated. */
    document: <E0 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.document', 0>>(value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.document', 0>, E0>): readonly [FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.document', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.document', [this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.document', 0>>(value)] as const),
    /** `spdx.relationships(value)`, stated. */
    relationships: <E0 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.relationships', 0>>(value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.relationships', 0>, E0>): readonly [FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.relationships', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.relationships', [this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.relationships', 0>>(value)] as const),
    /** `spdx.annotations(word, value)`, stated. */
    annotations: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.annotations', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.annotations', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.annotations', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.annotations', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.annotations', 0>>(value)] as const),
    /** `spdx.attributionTexts(word, value)`, stated. */
    attributionTexts: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.attributionTexts', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.attributionTexts', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.attributionTexts', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.attributionTexts', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.attributionTexts', 0>>(value)] as const),
    /** `spdx.builtDate(word, value)`, stated. */
    builtDate: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.builtDate', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.builtDate', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.builtDate', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.builtDate', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.builtDate', 0>>(value)] as const),
    /** `spdx.checksums(word, value)`, stated. */
    checksums: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.checksums', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.checksums', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.checksums', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.checksums', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.checksums', 0>>(value)] as const),
    /** `spdx.comment(word, value)`, stated. */
    comment: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.comment', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.comment', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.comment', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.comment', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.comment', 0>>(value)] as const),
    /** `spdx.copyrightText(word, value)`, stated. */
    copyrightText: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.copyrightText', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.copyrightText', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.copyrightText', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.copyrightText', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.copyrightText', 0>>(value)] as const),
    /** `spdx.description(word, value)`, stated. */
    description: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.description', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.description', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.description', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.description', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.description', 0>>(value)] as const),
    /** `spdx.downloadLocation(word, value)`, stated. */
    downloadLocation: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.downloadLocation', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.downloadLocation', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.downloadLocation', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.downloadLocation', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.downloadLocation', 0>>(value)] as const),
    /** `spdx.externalRefs(word, value)`, stated. */
    externalRefs: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.externalRefs', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.externalRefs', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.externalRefs', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.externalRefs', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.externalRefs', 0>>(value)] as const),
    /** `spdx.filesAnalyzed(word, value)`, stated. */
    filesAnalyzed: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.filesAnalyzed', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.filesAnalyzed', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.filesAnalyzed', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.filesAnalyzed', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.filesAnalyzed', 0>>(value)] as const),
    /** `spdx.hasFiles(word, value)`, stated. */
    hasFiles: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.hasFiles', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.hasFiles', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.hasFiles', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.hasFiles', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.hasFiles', 0>>(value)] as const),
    /** `spdx.homepage(word, value)`, stated. */
    homepage: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.homepage', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.homepage', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.homepage', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.homepage', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.homepage', 0>>(value)] as const),
    /** `spdx.licenseComments(word, value)`, stated. */
    licenseComments: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseComments', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseComments', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseComments', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.licenseComments', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseComments', 0>>(value)] as const),
    /** `spdx.licenseConcluded(word, value)`, stated. */
    licenseConcluded: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseConcluded', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseConcluded', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseConcluded', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.licenseConcluded', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseConcluded', 0>>(value)] as const),
    /** `spdx.licenseDeclared(word, value)`, stated. */
    licenseDeclared: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseDeclared', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseDeclared', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseDeclared', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.licenseDeclared', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseDeclared', 0>>(value)] as const),
    /** `spdx.licenseInfoFromFiles(word, value)`, stated. */
    licenseInfoFromFiles: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseInfoFromFiles', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseInfoFromFiles', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseInfoFromFiles', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.licenseInfoFromFiles', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseInfoFromFiles', 0>>(value)] as const),
    /** `spdx.name(word, value)`, stated. */
    name: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.name', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.name', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.name', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.name', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.name', 0>>(value)] as const),
    /** `spdx.originator(word, value)`, stated. */
    originator: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.originator', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.originator', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.originator', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.originator', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.originator', 0>>(value)] as const),
    /** `spdx.packageFileName(word, value)`, stated. */
    packageFileName: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.packageFileName', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.packageFileName', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.packageFileName', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.packageFileName', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.packageFileName', 0>>(value)] as const),
    /** `spdx.packageVerificationCode(word, value)`, stated. */
    packageVerificationCode: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.packageVerificationCode', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.packageVerificationCode', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.packageVerificationCode', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.packageVerificationCode', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.packageVerificationCode', 0>>(value)] as const),
    /** `spdx.primaryPackagePurpose(word, value)`, stated. */
    primaryPackagePurpose: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.primaryPackagePurpose', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.primaryPackagePurpose', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.primaryPackagePurpose', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.primaryPackagePurpose', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.primaryPackagePurpose', 0>>(value)] as const),
    /** `spdx.releaseDate(word, value)`, stated. */
    releaseDate: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.releaseDate', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.releaseDate', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.releaseDate', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.releaseDate', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.releaseDate', 0>>(value)] as const),
    /** `spdx.sourceInfo(word, value)`, stated. */
    sourceInfo: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.sourceInfo', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.sourceInfo', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.sourceInfo', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.sourceInfo', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.sourceInfo', 0>>(value)] as const),
    /** `spdx.summary(word, value)`, stated. */
    summary: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.summary', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.summary', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.summary', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.summary', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.summary', 0>>(value)] as const),
    /** `spdx.supplier(word, value)`, stated. */
    supplier: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.supplier', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.supplier', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.supplier', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.supplier', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.supplier', 0>>(value)] as const),
    /** `spdx.validUntilDate(word, value)`, stated. */
    validUntilDate: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.validUntilDate', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.validUntilDate', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.validUntilDate', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.validUntilDate', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.validUntilDate', 0>>(value)] as const),
    /** `spdx.versionInfo(word, value)`, stated. */
    versionInfo: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.versionInfo', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.versionInfo', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.versionInfo', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.versionInfo', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.versionInfo', 0>>(value)] as const),
    /** `spdx.dependencies(word, value)`, stated. */
    dependencies: <E1 = FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.dependencies', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.dependencies', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.dependencies', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('spdx.dependencies', [this.word(word), this.value<FactDeclared<typeof MICRO_SBOM_DECLARATIONS, 'spdx.dependencies', 0>>(value)] as const),
  }
}

/** Statements of MicroSBOM's stated predicates with values, each of its own subject. */
export class MicroSBOMStatements {
  readonly #state: MicroSBOMState

  constructor(state: MicroSBOMState) {
    this.#state = state
  }

  protected stated(name: string, subject: MicroSBOMSubject, values: readonly unknown[]): void {
    this.#state(name, subject, values)
  }

  generatedBy(subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['generatedBy']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'generatedBy', 0>): void {
    this.stated('generatedBy', subject, [value])
  }

  environment(subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['environment']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'environment', 0>): void {
    this.stated('environment', subject, [value])
  }

  definedAt(subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['definedAt']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'definedAt', 0>): void {
    this.stated('definedAt', subject, [value])
  }

  declaredAt(subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['declaredAt']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'declaredAt', 0>): void {
    this.stated('declaredAt', subject, [value])
  }

  writtenAt(subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['writtenAt']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'writtenAt', 0>): void {
    this.stated('writtenAt', subject, [value])
  }

  readonly cyclonedx = {
    bom: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.bom']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.bom', 0>): void => this.stated('cyclonedx.bom', subject, [value]),
    type: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.type']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.type', 0>): void => this.stated('cyclonedx.type', subject, [value]),
    'mime-type': (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.mime-type']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.mime-type', 0>): void => this.stated('cyclonedx.mime-type', subject, [value]),
    supplier: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.supplier']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.supplier', 0>): void => this.stated('cyclonedx.supplier', subject, [value]),
    manufacturer: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.manufacturer']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.manufacturer', 0>): void => this.stated('cyclonedx.manufacturer', subject, [value]),
    authors: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.authors']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.authors', 0>): void => this.stated('cyclonedx.authors', subject, [value]),
    author: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.author']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.author', 0>): void => this.stated('cyclonedx.author', subject, [value]),
    publisher: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.publisher']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.publisher', 0>): void => this.stated('cyclonedx.publisher', subject, [value]),
    group: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.group']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.group', 0>): void => this.stated('cyclonedx.group', subject, [value]),
    name: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.name']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.name', 0>): void => this.stated('cyclonedx.name', subject, [value]),
    version: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.version']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.version', 0>): void => this.stated('cyclonedx.version', subject, [value]),
    versionRange: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.versionRange']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.versionRange', 0>): void => this.stated('cyclonedx.versionRange', subject, [value]),
    isExternal: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.isExternal']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.isExternal', 0>): void => this.stated('cyclonedx.isExternal', subject, [value]),
    description: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.description']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.description', 0>): void => this.stated('cyclonedx.description', subject, [value]),
    scope: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.scope']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.scope', 0>): void => this.stated('cyclonedx.scope', subject, [value]),
    hashes: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.hashes']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.hashes', 0>): void => this.stated('cyclonedx.hashes', subject, [value]),
    licenses: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.licenses']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.licenses', 0>): void => this.stated('cyclonedx.licenses', subject, [value]),
    copyright: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.copyright']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.copyright', 0>): void => this.stated('cyclonedx.copyright', subject, [value]),
    patentAssertions: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.patentAssertions']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.patentAssertions', 0>): void => this.stated('cyclonedx.patentAssertions', subject, [value]),
    cpe: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.cpe']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.cpe', 0>): void => this.stated('cyclonedx.cpe', subject, [value]),
    purl: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.purl']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.purl', 0>): void => this.stated('cyclonedx.purl', subject, [value]),
    omniborId: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.omniborId']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.omniborId', 0>): void => this.stated('cyclonedx.omniborId', subject, [value]),
    swhid: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.swhid']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.swhid', 0>): void => this.stated('cyclonedx.swhid', subject, [value]),
    swid: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.swid']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.swid', 0>): void => this.stated('cyclonedx.swid', subject, [value]),
    modified: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.modified']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.modified', 0>): void => this.stated('cyclonedx.modified', subject, [value]),
    pedigree: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.pedigree']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.pedigree', 0>): void => this.stated('cyclonedx.pedigree', subject, [value]),
    externalReferences: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.externalReferences']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.externalReferences', 0>): void => this.stated('cyclonedx.externalReferences', subject, [value]),
    evidence: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.evidence']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.evidence', 0>): void => this.stated('cyclonedx.evidence', subject, [value]),
    releaseNotes: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.releaseNotes']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.releaseNotes', 0>): void => this.stated('cyclonedx.releaseNotes', subject, [value]),
    modelCard: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.modelCard']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.modelCard', 0>): void => this.stated('cyclonedx.modelCard', subject, [value]),
    data: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.data']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.data', 0>): void => this.stated('cyclonedx.data', subject, [value]),
    cryptoProperties: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.cryptoProperties']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.cryptoProperties', 0>): void => this.stated('cyclonedx.cryptoProperties', subject, [value]),
    properties: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.properties']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.properties', 0>): void => this.stated('cyclonedx.properties', subject, [value]),
    tags: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.tags']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.tags', 0>): void => this.stated('cyclonedx.tags', subject, [value]),
    signature: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.signature']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.signature', 0>): void => this.stated('cyclonedx.signature', subject, [value]),
    purlIsRef: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.purlIsRef']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.purlIsRef', 0>): void => this.stated('cyclonedx.purlIsRef', subject, [value]),
    parent: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.parent']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.parent', 0>): void => this.stated('cyclonedx.parent', subject, [value]),
    dependencies: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['cyclonedx.dependencies']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'cyclonedx.dependencies', 0>): void => this.stated('cyclonedx.dependencies', subject, [value]),
  }

  readonly spdx = {
    document: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.document']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.document', 0>): void => this.stated('spdx.document', subject, [value]),
    relationships: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.relationships']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.relationships', 0>): void => this.stated('spdx.relationships', subject, [value]),
    annotations: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.annotations']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.annotations', 0>): void => this.stated('spdx.annotations', subject, [value]),
    attributionTexts: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.attributionTexts']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.attributionTexts', 0>): void => this.stated('spdx.attributionTexts', subject, [value]),
    builtDate: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.builtDate']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.builtDate', 0>): void => this.stated('spdx.builtDate', subject, [value]),
    checksums: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.checksums']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.checksums', 0>): void => this.stated('spdx.checksums', subject, [value]),
    comment: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.comment']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.comment', 0>): void => this.stated('spdx.comment', subject, [value]),
    copyrightText: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.copyrightText']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.copyrightText', 0>): void => this.stated('spdx.copyrightText', subject, [value]),
    description: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.description']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.description', 0>): void => this.stated('spdx.description', subject, [value]),
    downloadLocation: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.downloadLocation']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.downloadLocation', 0>): void => this.stated('spdx.downloadLocation', subject, [value]),
    externalRefs: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.externalRefs']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.externalRefs', 0>): void => this.stated('spdx.externalRefs', subject, [value]),
    filesAnalyzed: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.filesAnalyzed']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.filesAnalyzed', 0>): void => this.stated('spdx.filesAnalyzed', subject, [value]),
    hasFiles: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.hasFiles']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.hasFiles', 0>): void => this.stated('spdx.hasFiles', subject, [value]),
    homepage: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.homepage']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.homepage', 0>): void => this.stated('spdx.homepage', subject, [value]),
    licenseComments: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.licenseComments']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseComments', 0>): void => this.stated('spdx.licenseComments', subject, [value]),
    licenseConcluded: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.licenseConcluded']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseConcluded', 0>): void => this.stated('spdx.licenseConcluded', subject, [value]),
    licenseDeclared: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.licenseDeclared']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseDeclared', 0>): void => this.stated('spdx.licenseDeclared', subject, [value]),
    licenseInfoFromFiles: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.licenseInfoFromFiles']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.licenseInfoFromFiles', 0>): void => this.stated('spdx.licenseInfoFromFiles', subject, [value]),
    name: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.name']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.name', 0>): void => this.stated('spdx.name', subject, [value]),
    originator: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.originator']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.originator', 0>): void => this.stated('spdx.originator', subject, [value]),
    packageFileName: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.packageFileName']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.packageFileName', 0>): void => this.stated('spdx.packageFileName', subject, [value]),
    packageVerificationCode: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.packageVerificationCode']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.packageVerificationCode', 0>): void => this.stated('spdx.packageVerificationCode', subject, [value]),
    primaryPackagePurpose: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.primaryPackagePurpose']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.primaryPackagePurpose', 0>): void => this.stated('spdx.primaryPackagePurpose', subject, [value]),
    releaseDate: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.releaseDate']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.releaseDate', 0>): void => this.stated('spdx.releaseDate', subject, [value]),
    sourceInfo: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.sourceInfo']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.sourceInfo', 0>): void => this.stated('spdx.sourceInfo', subject, [value]),
    summary: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.summary']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.summary', 0>): void => this.stated('spdx.summary', subject, [value]),
    supplier: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.supplier']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.supplier', 0>): void => this.stated('spdx.supplier', subject, [value]),
    validUntilDate: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.validUntilDate']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.validUntilDate', 0>): void => this.stated('spdx.validUntilDate', subject, [value]),
    versionInfo: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.versionInfo']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.versionInfo', 0>): void => this.stated('spdx.versionInfo', subject, [value]),
    dependencies: (subject: MicroSBOMHandleFor<(typeof MICRO_SBOM_DECLARATIONS)['spdx.dependencies']['context']>, value: FactDeclaredValue<typeof MICRO_SBOM_DECLARATIONS, 'spdx.dependencies', 0>): void => this.stated('spdx.dependencies', subject, [value]),
  }
}

export type MicroSBOMQueries<Scope extends MicroSBOMScope = MicroSBOMScope> = FactQueries<MicroSBOMShape, Scope>

/** Queries whose patterns `scope` makes. */
export function microSBOMQueriesOf<Scope extends MicroSBOMScope>(scope: (recording: boolean) => Scope): MicroSBOMQueries<Scope> {
  return new FactQueries<MicroSBOMShape, Scope>(scope, ($) => $.group(), ['?workspace', '?key', '?group'])
}

export function microSBOMQueries(): MicroSBOMQueries {
  return microSBOMQueriesOf((recording) => new MicroSBOMScope(recording))
}

export function microSBOMBuilder(): MicroSBOMBuilder<MicroSBOMStatements> {
  return new MicroSBOMBuilder(MICRO_SBOM_DECLARATIONS, {}, (state) => new MicroSBOMStatements(state))
}
