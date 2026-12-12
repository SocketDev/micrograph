use std::sync::Arc;

use crate::graph::layout::laid_out;
use crate::overlay::declarations::{Declared, declaration_of};
use crate::overlay::error::{Read, Refusal};
use crate::overlay::load::{Document, read_document, space_spot};
use crate::overlay::ordered::Json;
use crate::overlay::owners::Owner;
use crate::overlay::records::Kept;
use crate::overlay::registry::{Declaration, Registry};
use crate::spec::Spec;
use crate::util::js::compare_code_units;
use crate::util::seeded::HashMap;

/// An overlay a document has records of.
pub struct DocumentOverlay {
    /// As §3a keys it: its name, or `name#i`, *i* its declaration's index, on a clash.
    pub key: String,
    pub name: String,
    pub subject: String,
    pub repeatable: bool,
    /// In the one spelling a declaration writes.
    pub value: Json,
    /// The types `value` names, by their indices in `types`.
    pub uses: Vec<usize>,
    /// False for a built-in, which documents never declare.
    pub declared: bool,
    pub registered: bool,
}

/// A named or shared type an overlay uses, directly or through other types.
pub struct DocumentType {
    pub name: String,
    pub shared: bool,
    pub value: Json,
    pub uses: Vec<usize>,
}

pub struct DocumentOverlays {
    /// By key, in code-unit order.
    pub overlays: Vec<DocumentOverlay>,
    /// Each after those it uses, in the order a walk of the overlays by key
    /// finishes them.
    pub types: Vec<DocumentType>,
}

/// The overlays a document has records of, read from its declarations and
/// the names and declarations of its records alone.
pub fn document_overlays(
    spec: &Spec,
    json: &[u8],
    registry: &Registry,
    built_ins: impl Into<Arc<Registry>>,
) -> Read<DocumentOverlays> {
    let text = laid_out(spec, json)?;
    let Document {
        owners, records, ..
    } = read_document(spec, text, registry, built_ins, Kept::Names)?.map_err(Refusal::Overlay)?;
    let mut listed: Vec<(&Owner, &String, bool)> = Vec::new();
    for (key, _) in &records.scoped {
        space_spot(&owners, key).map_err(|refusal| match refusal {
            Refusal::Overlay(error) => Refusal::Overlay(owners.written_error(&error)),
            other => other,
        })?;
        let owner = owners
            .owner_of_spot(key)
            .expect("a scoped record is keyed by its owner");
        if let Declaration::Overlay {
            subject,
            repeatable,
            ..
        } = &owner.spec
        {
            listed.push((owner, subject, *repeatable));
        }
    }
    listed.sort_by(|(x, ..), (y, ..)| compare_code_units(&x.key, &y.key));
    listed.dedup_by(|(x, ..), (y, ..)| x.key == y.key);
    let keys: Vec<&str> = listed
        .iter()
        .map(|(owner, ..)| owner.key.as_str())
        .collect();
    let mut keyed: Vec<_> = owners
        .document_keys(&keys)
        .into_iter()
        .zip(listed)
        .collect();
    keyed.sort_by(|(x, _), (y, _)| compare_code_units(x, y));
    let mut types = Types::default();
    let overlays = keyed
        .into_iter()
        .map(|(key, (owner, subject, repeatable))| {
            let declaration = match &owner.declared {
                Some(declared) => declared.clone(),
                None => {
                    let built_in = owners
                        .built_ins
                        .get(&owner.name)
                        .expect("an undeclared overlay is a built-in");
                    declaration_of(&owner.name, built_in)
                }
            };
            DocumentOverlay {
                key,
                name: owner.name.clone(),
                subject: subject.clone(),
                repeatable,
                value: declaration.value.clone(),
                uses: types.uses(&declaration),
                declared: owner.declared.is_some(),
                registered: owner.registered,
            }
        })
        .collect();
    Ok(DocumentOverlays {
        overlays,
        types: types.listed,
    })
}

#[derive(Default)]
struct Types {
    listed: Vec<DocumentType>,
    by_digest: HashMap<String, usize>,
}

impl Types {
    // Without recursion: a chain of uses is as long as a document makes it.
    fn uses(&mut self, declaration: &Declared) -> Vec<usize> {
        for use_ in &declaration.uses {
            let mut pending: Vec<(Arc<Declared>, usize)> = vec![(use_.clone(), 0)];
            while let Some((at, next)) = pending.last_mut() {
                if self.by_digest.contains_key(&at.digest) {
                    pending.pop();
                    continue;
                }
                if let Some(below) = at.uses.get(*next).cloned() {
                    *next += 1;
                    pending.push((below, 0));
                    continue;
                }
                let at = at.clone();
                pending.pop();
                let uses = self.indices(&at);
                self.by_digest.insert(at.digest.clone(), self.listed.len());
                self.listed.push(DocumentType {
                    name: at.name.clone(),
                    shared: at.shared,
                    value: at.value.clone(),
                    uses,
                });
            }
        }
        self.indices(declaration)
    }

    fn indices(&self, declaration: &Declared) -> Vec<usize> {
        declaration
            .uses
            .iter()
            .map(|use_| self.by_digest[&use_.digest])
            .collect()
    }
}

impl DocumentOverlays {
    pub fn json(&self) -> String {
        let indices =
            |uses: &[usize]| Json::Array(uses.iter().map(|&at| Json::Number(at as f64)).collect());
        let text = |text: &str| Json::String(text.to_string());
        let overlays = self
            .overlays
            .iter()
            .map(|overlay| {
                Json::Object(vec![
                    ("key".into(), text(&overlay.key)),
                    ("name".into(), text(&overlay.name)),
                    ("subject".into(), text(&overlay.subject)),
                    ("repeatable".into(), Json::Bool(overlay.repeatable)),
                    ("value".into(), overlay.value.clone()),
                    ("uses".into(), indices(&overlay.uses)),
                    ("declared".into(), Json::Bool(overlay.declared)),
                    ("registered".into(), Json::Bool(overlay.registered)),
                ])
            })
            .collect();
        let types = self
            .types
            .iter()
            .map(|type_| {
                Json::Object(vec![
                    ("name".into(), text(&type_.name)),
                    ("shared".into(), Json::Bool(type_.shared)),
                    ("value".into(), type_.value.clone()),
                    ("uses".into(), indices(&type_.uses)),
                ])
            })
            .collect();
        Json::Object(vec![
            ("overlays".into(), Json::Array(overlays)),
            ("types".into(), Json::Array(types)),
        ])
        .text()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::declarations::declared;

    fn type_(name: &str, value: &str, uses: &[Arc<Declared>]) -> Arc<Declared> {
        let value = serde_json::from_str(value).expect("a type");
        Arc::new(declared(name, None, false, false, value, uses, &[]))
    }

    #[test]
    fn lists_two_types_of_one_name_apart() {
        let string = type_("T", r#"{"type":"string"}"#, &[]);
        let wrapped = type_("A", r#"{"ref":"T"}"#, &[string]);
        let natural = type_("T", r#"{"type":"natural"}"#, &[]);
        let value = r#"{"type":"object","properties":{"a":{"ref":"A"},"t":{"ref":"T"}}}"#;
        let overlay = declared(
            "o",
            Some("package".into()),
            false,
            false,
            serde_json::from_str(value).expect("a type"),
            &[wrapped, natural],
            &[],
        );
        let mut types = Types::default();
        assert_eq!(types.uses(&overlay), [1, 2]);
        let listed: Vec<_> = types
            .listed
            .iter()
            .map(|type_| (type_.name.as_str(), type_.value.text(), type_.uses.clone()))
            .collect();
        assert_eq!(
            listed,
            [
                ("T", r#"{"type":"string"}"#.to_string(), vec![]),
                ("A", r#"{"ref":"T"}"#.to_string(), vec![0]),
                ("T", r#"{"type":"natural"}"#.to_string(), vec![]),
            ]
        );
    }

    #[test]
    fn lists_a_chain_of_uses_as_long_as_a_document_makes_it() {
        let mut below = type_("T", r#"{"type":"string"}"#, &[]);
        for _ in 0..100_000 {
            below = type_("T", r#"{"ref":"T"}"#, &[below]);
        }
        let overlay = declared(
            "o",
            Some("package".into()),
            false,
            false,
            serde_json::from_str(r#"{"ref":"T"}"#).expect("a type"),
            &[below],
            &[],
        );
        let mut types = Types::default();
        assert_eq!(types.uses(&overlay), [100_000]);
        assert_eq!(types.listed.len(), 100_001);
    }
}
