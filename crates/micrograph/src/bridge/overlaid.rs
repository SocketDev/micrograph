use std::sync::Arc;

use rustc_hash::FxHashMap as HashMap;
use serde_json::Value as Json;

use crate::overlay::declarations::Declared;
use crate::overlay::error::Read;
use crate::overlay::json::Id;
use crate::overlay::load::Loaded;
use crate::overlay::ordered::Json as Ordered;
use crate::overlay::registry::{Declaration, Registry};
use crate::overlay::types::{Type, ValueType, same_type};
use crate::query::overlays::Overlays;
use crate::util::stack::deeper;
use crate::work::{Done, Fail, error};

/// A named type as declared: its name, value type and the named types it uses.
pub struct Named {
    pub name: String,
    pub value: Json,
    pub uses: Vec<Arc<Named>>,
}

/// An overlay as its reader took it: a built-in by its name, or a
/// declaration's name, subject kind and value type.
pub struct Stated {
    pub name: String,
    pub subject: String,
    pub declared: Option<(Json, Vec<Arc<Named>>)>,
}

/// Overlay values by subject path, positions in the records bridged.
pub trait Overlaid {
    fn stated(&self) -> Done<Vec<Stated>>;

    /// Each value of the overlay at `at`, a repeatable one's each and a
    /// single-valued one's claims each, with its subject's path.
    fn each_value(
        &mut self,
        at: usize,
        visit: &mut dyn FnMut(&[i32], &Json) -> Done<()>,
    ) -> Read<()>;
}

fn serde(json: &Ordered) -> Done<Json> {
    serde_json::from_str(&json.text())
        .or_else(|problem| error(format!("A value type is no JSON: {problem}")))
}

fn named_of(
    declared: &Arc<Declared>,
    known: &mut HashMap<*const Declared, Arc<Named>>,
) -> Done<Arc<Named>> {
    if let Some(named) = known.get(&Arc::as_ptr(declared)) {
        return Ok(named.clone());
    }
    let uses = deeper(|| uses_of(&declared.uses, known))?;
    let named = Arc::new(Named {
        name: declared.name.clone(),
        value: serde(&declared.value)?,
        uses,
    });
    known.insert(Arc::as_ptr(declared), named.clone());
    Ok(named)
}

fn uses_of(
    uses: &[Arc<Declared>],
    known: &mut HashMap<*const Declared, Arc<Named>>,
) -> Done<Vec<Arc<Named>>> {
    uses.iter().map(|used| named_of(used, known)).collect()
}

impl Overlaid for Loaded {
    fn stated(&self) -> Done<Vec<Stated>> {
        let mut known = HashMap::default();
        self.overlays
            .iter()
            .map(|overlay| {
                let Some(owner) = self.owners.owner(&overlay.key) else {
                    return error(format!("No owner of overlay {}", overlay.key));
                };
                let declared = match &owner.declared {
                    Some(declared) => Some((
                        serde(&declared.value)?,
                        uses_of(&declared.uses, &mut known)?,
                    )),
                    None => None,
                };
                Ok(Stated {
                    name: owner.name.clone(),
                    subject: overlay.kind.clone(),
                    declared,
                })
            })
            .collect()
    }

    fn each_value(
        &mut self,
        at: usize,
        visit: &mut dyn FnMut(&[i32], &Json) -> Done<()>,
    ) -> Read<()> {
        let mut last: Option<(Id, Json)> = None;
        self.each_at(at, &mut |pool, path, values| {
            for &value in values {
                let json = match &last {
                    Some((id, json)) if *id == value => json,
                    _ => &last.insert((value, pool.json(value))).1,
                };
                visit(path, json)?;
            }
            Ok(())
        })
    }
}

/// The overlays an engine holds, by the names its registry declares them
/// under; one of a built-in's name, subject and type is that built-in, which
/// no declaration may be (§8 O1).
pub struct EngineOverlays<'a> {
    overlays: &'a Overlays,
    keys: Vec<&'a str>,
    built_ins: &'a Registry,
}

impl<'a> EngineOverlays<'a> {
    pub fn new(overlays: &'a Overlays, built_ins: &'a Registry) -> EngineOverlays<'a> {
        let mut keys: Vec<&str> = overlays.values.keys().map(String::as_str).collect();
        keys.sort_unstable();
        EngineOverlays {
            overlays,
            keys,
            built_ins,
        }
    }
}

fn typed(
    value: &Type,
    known: &mut HashMap<*const ValueType, Arc<Named>>,
) -> Done<(Json, Vec<Arc<Named>>)> {
    let Some((json, named)) = value.json() else {
        return error("A value type names two types one name");
    };
    let uses = named
        .iter()
        .map(|(name, named)| {
            if let Some(known) = known.get(&Arc::as_ptr(named)) {
                return Ok(known.clone());
            }
            let ValueType::Named { value, .. } = &**named else {
                return error(format!("{name} is no named type"));
            };
            let (value, uses) = deeper(|| typed(value, known))?;
            let typed = Arc::new(Named {
                name: name.clone(),
                value,
                uses,
            });
            known.insert(Arc::as_ptr(named), typed.clone());
            Ok(typed)
        })
        .collect::<Done<_>>()?;
    Ok((serde(&json)?, uses))
}

impl Overlaid for EngineOverlays<'_> {
    fn stated(&self) -> Done<Vec<Stated>> {
        let mut known = HashMap::default();
        self.keys
            .iter()
            .map(|&key| {
                let Some((subject, value)) = self.overlays.declared.get(key) else {
                    return Err(Fail::Error(format!("Overlay {key} is not declared")));
                };
                let built_in = match self.built_ins.get(key) {
                    Some(Declaration::Overlay {
                        subject: of,
                        value: type_,
                        ..
                    }) => of == subject && same_type(type_, value),
                    _ => false,
                };
                Ok(Stated {
                    name: key.to_string(),
                    subject: subject.clone(),
                    declared: match built_in {
                        true => None,
                        false => Some(typed(value, &mut known)?),
                    },
                })
            })
            .collect()
    }

    fn each_value(
        &mut self,
        at: usize,
        visit: &mut dyn FnMut(&[i32], &Json) -> Done<()>,
    ) -> Read<()> {
        let Some(key) = self.keys.get(at) else {
            return Err(Fail::Error(format!("No overlay at {at}")).into());
        };
        let values = &self.overlays.values[*key];
        let (mut path, mut last) = (Vec::new(), None);
        for (prefix, range, numbers) in values.runs() {
            path.clear();
            path.extend_from_slice(prefix);
            path.push(0);
            for (offset, at) in range.enumerate() {
                *path.last_mut().expect("a path") = values.last(at);
                let number = numbers.at(offset);
                let json = match &last {
                    Some((known, json)) if *known == number => json,
                    _ => {
                        let text = &values.texts()[number as usize];
                        let json = serde_json::from_str(text).map_err(|problem| {
                            Fail::Error(format!("A value is no JSON: {problem}"))
                        })?;
                        &last.insert((number, json)).1
                    }
                };
                visit(&path, json)?;
            }
        }
        Ok(())
    }
}
