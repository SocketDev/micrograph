use rustc_hash::FxHashMap as HashMap;

use serde::Deserialize;

use crate::work::{Done, Rule, error, query_error};

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Arity {
    One,
    Optional,
    Ordered,
    Set,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Slot {
    pub role: String,
    pub name: String,
    pub arity: Arity,
    pub target_kind: i32,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum ParseStep {
    String { string: usize },
    Slot { slot: usize },
}

#[derive(Deserialize)]
pub struct Form {
    pub index: usize,
    pub slots: Vec<Slot>,
    pub flags: Vec<bool>,
    pub parse: Vec<ParseStep>,
    pub required: Vec<String>,
    pub allowed: Vec<String>,
}

#[derive(Deserialize)]
pub struct StringField {
    pub name: String,
    pub optional: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Kind {
    pub index: usize,
    pub name: String,
    pub strings: Vec<StringField>,
    pub flag_names: Vec<String>,
    pub roles: Vec<String>,
    pub forms: Vec<Form>,
    pub default_form: usize,
    pub discriminators: Vec<String>,
}

#[derive(Deserialize, Clone, Copy)]
pub struct Rewrite {
    pub slot: usize,
    pub from: usize,
    pub to: usize,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub struct Crossing {
    pub via: usize,
    pub into: i32,
    pub enter: usize,
    #[serde(rename = "match")]
    pub match_: usize,
}

#[derive(Deserialize)]
pub struct Walk {
    pub name: String,
    pub from: i32,
    pub roots: usize,
    pub step: usize,
    pub node: i32,
    pub rewrite: Option<Rewrite>,
    pub cross: Option<Crossing>,
    pub unresolved: Option<WalkFlag>,
    #[serde(default)]
    pub incomplete: Option<WalkFlag>,
}

/// A walk flag's index among the flags of `N` and of `from`, where each declares it.
#[derive(Deserialize, Clone, Copy)]
pub struct WalkFlag {
    #[serde(default)]
    pub node: Option<usize>,
    #[serde(default)]
    pub from: Option<usize>,
}

impl WalkFlag {
    pub fn of(&self, walk: &Walk, kind: i32) -> Option<usize> {
        if kind == walk.node {
            self.node
        } else if kind == walk.from {
            self.from
        } else {
            None
        }
    }
}

#[derive(Deserialize, Clone, Copy)]
pub struct Dependencies {
    pub kind: i32,
    pub slot: usize,
}

#[derive(Deserialize)]
pub struct Domain {
    pub walk: String,
    pub package: i32,
    pub dependencies: Dependencies,
    pub uses: Option<String>,
    pub unreached: Option<String>,
    pub workspace: Option<String>,
    pub reads: Option<String>,
}

impl Domain {
    pub fn uses(&self) -> Done<&str> {
        bound(&self.uses, "uses")
    }

    pub fn unreached(&self) -> Done<&str> {
        bound(&self.unreached, "unreached")
    }

    pub fn workspace(&self) -> Done<&str> {
        bound(&self.workspace, "workspace")
    }

    pub fn reads(&self) -> Done<&str> {
        bound(&self.reads, "reads")
    }
}

fn bound<'a>(field: &'a Option<String>, name: &str) -> Done<&'a str> {
    match field {
        Some(field) => Ok(field),
        None => query_error(Rule::Spec, format!("The spec's domain binds no {name}")),
    }
}

#[derive(Deserialize)]
pub struct PathTrie {
    pub slot: usize,
    pub leaf: bool,
    pub below: Vec<PathTrie>,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum UnionPart {
    Each { each: usize, walk: String },
    Level { walk: String },
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Level {
    Block {
        kind: i32,
    },
    Slot {
        slot: usize,
        kind: i32,
    },
    Walk {
        walk: String,
        kind: i32,
    },
    Union {
        parts: Vec<UnionPart>,
        kind: i32,
    },
    Reach {
        roots: Vec<PathTrie>,
        step: usize,
        collect: Vec<PathTrie>,
        reached: usize,
        kind: i32,
    },
}

impl Level {
    pub fn kind(&self) -> i32 {
        match self {
            Level::Block { kind }
            | Level::Slot { kind, .. }
            | Level::Walk { kind, .. }
            | Level::Union { kind, .. }
            | Level::Reach { kind, .. } => *kind,
        }
    }
}

#[derive(Deserialize)]
pub struct Subject {
    pub name: String,
    pub levels: Vec<Level>,
    pub keys: Vec<String>,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(tag = "form", rename_all = "camelCase")]
pub enum LiftForm {
    End,
    Level,
    Reach,
    Name { slot: usize },
}

/// A name lift follows `slot` of the source's last node.
#[derive(Deserialize)]
pub struct SpecLift {
    pub from: String,
    pub to: String,
    #[serde(flatten)]
    pub form: LiftForm,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rules {
    pub record: String,
    pub form: String,
    pub member: String,
    pub target: String,
}

/// The parts of a compiled spec the engine reads, in the order the spec
/// declares them.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Spec {
    pub type_member: String,
    pub rules: Rules,
    pub kinds: Vec<Kind>,
    pub walks: Vec<Walk>,
    pub subjects: Vec<Subject>,
    #[serde(default)]
    pub lifts: Vec<SpecLift>,
    pub domain: Option<Domain>,
    #[serde(skip)]
    kind_index: HashMap<String, usize>,
    #[serde(skip)]
    walk_index: HashMap<String, usize>,
    #[serde(skip)]
    subject_index: HashMap<String, usize>,
}

impl Spec {
    pub fn parse(json: &str) -> Done<Spec> {
        let mut spec: Spec = match serde_json::from_str(json) {
            Ok(spec) => spec,
            Err(problem) => return error(format!("The engine cannot read the spec: {problem}")),
        };
        spec.kind_index = spec
            .kinds
            .iter()
            .enumerate()
            .map(|(at, kind)| (kind.name.clone(), at))
            .collect();
        spec.walk_index = spec
            .walks
            .iter()
            .enumerate()
            .map(|(at, walk)| (walk.name.clone(), at))
            .collect();
        spec.subject_index = spec
            .subjects
            .iter()
            .enumerate()
            .map(|(at, subject)| (subject.name.clone(), at))
            .collect();
        Ok(spec)
    }

    pub fn kind_named(&self, name: &str) -> Option<usize> {
        self.kind_index.get(name).copied()
    }

    pub fn walk(&self, name: &str) -> Option<&Walk> {
        self.walk_index.get(name).map(|&at| &self.walks[at])
    }

    pub fn domain_walk(&self) -> Done<(&Domain, &Walk)> {
        match &self.domain {
            Some(domain) => Ok((domain, self.walk_named(&domain.walk)?)),
            None => query_error(Rule::Spec, "The spec binds no domain".into()),
        }
    }

    pub fn walk_named(&self, name: &str) -> Done<&Walk> {
        match self.walk(name) {
            Some(walk) => Ok(walk),
            None => error(format!("The spec has no walk {name}")),
        }
    }

    pub fn form_has(&self, kind: i32, form: usize, flag: usize) -> bool {
        self.kind(kind)
            .and_then(|kind| kind.forms.get(form))
            .and_then(|form| form.flags.get(flag))
            .copied()
            .unwrap_or(false)
    }

    pub fn subject(&self, name: &str) -> Option<&Subject> {
        self.subject_index.get(name).map(|&at| &self.subjects[at])
    }

    pub fn kind(&self, index: i32) -> Option<&Kind> {
        usize::try_from(index)
            .ok()
            .and_then(|at| self.kinds.get(at))
    }
}

impl Kind {
    pub fn role(&self, slot: &str) -> Option<usize> {
        self.roles.iter().position(|role| role == slot)
    }

    pub fn field(&self, name: &str) -> Option<usize> {
        self.strings.iter().position(|string| string.name == name)
    }

    /// A form allows the members of the slots present in it.
    pub fn targets(&self, role: usize) -> impl Iterator<Item = i32> + '_ {
        self.forms.iter().filter_map(move |form| {
            let slot = form.slots.get(role)?;
            form.allowed
                .contains(&slot.name)
                .then_some(slot.target_kind)
        })
    }

    /// The form a record's members choose, as `graphFormOf` picks it.
    pub fn form_of(
        &self,
        has: impl Fn(&str) -> bool,
        is_true: impl Fn(&str) -> bool,
    ) -> Option<&Form> {
        if self.forms.len() == 1 {
            return self.forms.first();
        }
        for form in &self.forms {
            if form.required.iter().all(|member| has(member))
                && self
                    .discriminators
                    .iter()
                    .all(|member| !has(member) || form.allowed.contains(member))
            {
                return self
                    .flag_names
                    .iter()
                    .enumerate()
                    .all(|(at, name)| {
                        !form.flags.get(at).copied().unwrap_or(false) || is_true(name)
                    })
                    .then_some(form);
            }
        }
        None
    }

    /// Why a record of this kind has none of its forms, as `graphFormFailure` says.
    pub fn form_failure(
        &self,
        has: impl Fn(&str) -> bool,
        is_true: impl Fn(&str) -> bool,
    ) -> String {
        let is_flag = |member: &str| self.flag_names.iter().any(|name| name == member);
        let mut variants: Vec<&str> = Vec::new();
        for form in &self.forms {
            for member in &form.required {
                if !is_flag(member) && !variants.contains(&member.as_str()) {
                    variants.push(member);
                }
            }
        }
        if !variants.is_empty() && variants.iter().filter(|member| has(member)).count() != 1 {
            return format!("names exactly one of {}", variants.join(" and "));
        }
        let set: Vec<&str> = self
            .flag_names
            .iter()
            .map(String::as_str)
            .filter(|name| has(name))
            .collect();
        if let Some(untrue) = set.iter().find(|name| !is_true(name)) {
            return format!("has {untrue} other than true");
        }
        let sets = |form: &Form| -> Vec<&str> {
            self.flag_names
                .iter()
                .enumerate()
                .filter(|(at, _)| form.flags.get(*at).copied().unwrap_or(false))
                .map(|(_, name)| name.as_str())
                .collect()
        };
        let form = self
            .forms
            .iter()
            .filter(|candidate| {
                let flags = sets(candidate);
                set.iter().all(|name| flags.contains(name))
            })
            .min_by_key(|candidate| sets(candidate).len());
        let Some(form) = form.filter(|_| !set.is_empty()) else {
            return "has none of its forms".to_string();
        };
        let missing: Vec<&str> = sets(form)
            .into_iter()
            .filter(|name| !set.contains(name))
            .collect();
        if !missing.is_empty() {
            return format!(
                "is {} only when {} too",
                set.join(" and "),
                missing.join(" and ")
            );
        }
        let others: Vec<&str> = self
            .discriminators
            .iter()
            .map(String::as_str)
            .filter(|member| {
                !form.allowed.iter().any(|allowed| allowed == member)
                    && !variants.contains(member)
                    && !is_flag(member)
            })
            .collect();
        let slots: Vec<&str> = form
            .required
            .iter()
            .map(String::as_str)
            .filter(|member| !is_flag(member))
            .collect();
        let without = if others.is_empty() {
            String::new()
        } else {
            format!(" with no {}", others.join(" or "))
        };
        format!(
            "is {} only as a {} {}{without}",
            set.join(" and "),
            slots.join(" and "),
            self.name
        )
    }
}
