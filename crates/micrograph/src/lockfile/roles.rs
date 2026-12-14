use crate::graph::records::Records;
use crate::lockfile::form::{LockfileForm, Shape, bind_extensions, flag_bits};
use crate::spec::{Kind, NodeCheck, Spec};
use crate::util::bytes::HeapBytes;
use crate::work::{Done, error};

/// The kinds and slots a workspace is written and read with: those the
/// spec's `lockfileForm` names, and by name the workspace's `root`, a
/// member's `key` and `package`, a group's `name` and a package's `id`.
pub struct Roles {
    form: LockfileForm,
    pub(super) replacement: i32,
    pub(super) root: usize,
    pub(super) key: usize,
    pub(super) package: usize,
    pub(super) package_kind: i32,
    pub(super) id: usize,
    pub(super) name: usize,
    group_flags: Vec<usize>,
    // By the label kind's place in `labels`, then the flag bits.
    dependency_forms: Vec<Option<usize>>,
    group_forms: Vec<Option<usize>>,
    names: Vec<String>,
    flag_names: Vec<String>,
    // The rules a second member of one key, and a module dependency on no member, break.
    pub(super) distinct_keys: String,
    pub(super) reached_within: String,
}

impl HeapBytes for Roles {
    fn heap_bytes(&self) -> usize {
        self.form.heap_bytes()
            + self.group_flags.heap_bytes()
            + self.dependency_forms.heap_bytes()
            + self.group_forms.heap_bytes()
            + self.names.heap_bytes()
            + self.flag_names.heap_bytes()
            + self.distinct_keys.heap_bytes()
            + self.reached_within.heap_bytes()
    }
}

fn bind_fail<T>(detail: String) -> Done<T> {
    error(format!(
        "Spec extension {} cannot write a workspace: {detail}",
        LockfileForm::NAME
    ))
}

pub(super) fn kind_of(spec: &Spec, kind: i32) -> Done<&Kind> {
    match spec.kind(kind) {
        Some(found) => Ok(found),
        None => bind_fail(format!("it names no kind {kind}")),
    }
}

fn role_of(kind: &Kind, role: &str) -> Done<usize> {
    match kind.role(role) {
        Some(slot) => Ok(slot),
        None => bind_fail(format!("{} has no {role}", kind.name)),
    }
}

fn field_of(kind: &Kind, name: &str) -> Done<usize> {
    match kind.field(name) {
        Some(field) => Ok(field),
        None => bind_fail(format!("{} has no {name}", kind.name)),
    }
}

fn flags_of(kind: &Kind, names: &[String]) -> Done<Vec<usize>> {
    names
        .iter()
        .map(
            |name| match kind.flag_names.iter().position(|flag| flag == name) {
                Some(at) => Ok(at),
                None => bind_fail(format!("{} has no flag {name}", kind.name)),
            },
        )
        .collect()
}

fn only_strings(kind: &Kind, given: &[usize]) -> Done<()> {
    match kind
        .strings
        .iter()
        .enumerate()
        .find(|&(at, string)| !string.optional && !given.contains(&at))
    {
        Some((_, string)) => bind_fail(format!("it gives no {} {}", kind.name, string.name)),
        None => Ok(()),
    }
}

fn form_with(
    kind: &Kind,
    flags: &[usize],
    bits: u32,
    fits: impl Fn(usize) -> bool,
) -> Done<Option<usize>> {
    let mut found = None;
    for form in &kind.forms {
        let set = |flag: usize| {
            flags
                .iter()
                .position(|&at| at == flag)
                .is_some_and(|bit| bits & (1 << bit) != 0)
        };
        let alike = form
            .flags
            .iter()
            .enumerate()
            .all(|(flag, &has)| has == set(flag));
        if alike && fits(form.index) {
            if found.is_some() {
                return bind_fail(format!("{} has two forms {}", kind.name, form.name));
            }
            found = Some(form.index);
        }
    }
    Ok(found)
}

impl Roles {
    pub fn bind(spec: &Spec) -> Done<Roles> {
        let mut forms = bind_extensions(spec)?;
        let form = match (forms.pop(), forms.is_empty()) {
            (Some(form), true) => form,
            (None, _) => return bind_fail("the spec has no such extension".into()),
            (Some(_), false) => return bind_fail("the spec has two".into()),
        };
        let shape = form.shape();
        let scope = kind_of(spec, shape.scope)?;
        let member = kind_of(spec, shape.member)?;
        let group = kind_of(spec, shape.group)?;
        let dependency = kind_of(spec, shape.dependency)?;
        let replacement = group.forms[group.default_form].slots[shape.replacements].target_kind;
        let root = role_of(scope, "root")?;
        let key = field_of(member, "key")?;
        let package = role_of(member, "package")?;
        let package_kind = member.forms[member.default_form].slots[package].target_kind;
        let packages = kind_of(spec, package_kind)?;
        let id = field_of(packages, "id")?;
        let name = field_of(group, "name")?;
        let labels = &shape.labels;
        if labels.len() != 2 || !labels.contains(&package_kind) || !labels.contains(&shape.member) {
            return bind_fail(format!(
                "its labels are not {}'s {} and {}",
                member.name, packages.name, member.name
            ));
        }
        let Some(distinct_keys) = spec.node_rules[shape.scope as usize]
            .iter()
            .find(|rule| {
                matches!(rule.check, NodeCheck::DistinctBy { slot, field }
                    if slot == shape.members && field == key)
            })
            .map(|rule| rule.rule.clone())
        else {
            return bind_fail(format!(
                "no rule keeps a {}'s member keys distinct",
                scope.name
            ));
        };
        let Some(reached_within) = spec
            .reached_within
            .as_ref()
            .filter(|within| within.scope == shape.scope && within.within == shape.members)
            .map(|within| within.rule.clone())
        else {
            return bind_fail(format!(
                "no rule keeps a {}'s module dependencies on its members",
                scope.name
            ));
        };
        only_strings(scope, &[])?;
        only_strings(member, &[key])?;
        only_strings(group, &[name])?;
        only_strings(dependency, &[])?;
        only_strings(kind_of(spec, replacement)?, &[])?;
        let flag_names: Vec<String> = shape
            .flags
            .iter()
            .map(|&flag| dependency.flag_names[flag].clone())
            .collect();
        let group_flags = flags_of(group, &flag_names)?;
        let combinations = 1u32 << shape.flags.len();
        let mut dependency_forms = Vec::new();
        for &label in &shape.labels {
            for bits in 0..combinations {
                dependency_forms.push(form_with(dependency, &shape.flags, bits, |form| {
                    let slot = &dependency.forms[form].slots[shape.via];
                    slot.target_kind == label && dependency.forms[form].allowed.contains(&slot.name)
                })?);
            }
        }
        let group_forms = (0..combinations)
            .map(|bits| form_with(group, &group_flags, bits, |_| true))
            .collect::<Done<_>>()?;
        Ok(Roles {
            replacement,
            root,
            key,
            package,
            package_kind,
            id,
            name,
            group_flags,
            dependency_forms,
            group_forms,
            names: spec.kinds.iter().map(|kind| kind.name.clone()).collect(),
            flag_names,
            distinct_keys,
            reached_within,
            form,
        })
    }

    pub(super) fn shape(&self) -> &Shape {
        self.form.shape()
    }

    pub(super) fn flag_count(&self) -> u32 {
        self.shape().flags.len() as u32
    }

    pub(super) fn name(&self, kind: i32) -> &str {
        &self.names[kind as usize]
    }

    /// Flag bits in `names`' order, mapped to the spec's; `names` lists
    /// exactly the flags the spec's `lockfileForm` does.
    pub fn flag_order(&self, names: &[String]) -> Done<FlagOrder> {
        let mut bits_of = Vec::with_capacity(names.len());
        for name in names {
            match self.flag_names.iter().position(|flag| flag == name) {
                Some(bit) if !bits_of.contains(&bit) => bits_of.push(bit),
                _ => break,
            }
        }
        if bits_of.len() != names.len() || names.len() != self.flag_names.len() {
            return bind_fail(format!(
                "it lists flags {}, not {}",
                self.flag_names.join(", "),
                names.join(", ")
            ));
        }
        let to_spec: Vec<u32> = (0..1u32 << names.len())
            .map(|given| {
                bits_of
                    .iter()
                    .enumerate()
                    .filter(|&(at, _)| given & (1 << at) != 0)
                    .fold(0, |bits, (_, &bit)| bits | (1 << bit))
            })
            .collect();
        let mut from_spec = vec![0; to_spec.len()];
        for (given, &bits) in to_spec.iter().enumerate() {
            from_spec[bits as usize] = given as u32;
        }
        Ok(FlagOrder { to_spec, from_spec })
    }

    pub(super) fn no_form<T>(&self, kind: i32, subject: i32, bits: u32) -> Done<T> {
        error(format!(
            "No {} form has a {} subject and flags {bits}",
            self.name(kind),
            self.name(subject)
        ))
    }

    fn label_order(&self, kind: i32) -> usize {
        self.shape()
            .labels
            .iter()
            .position(|&label| label == kind)
            .unwrap_or_else(|| panic!("Kind {kind} is no label"))
    }

    pub(super) fn dependency_form(&self, kind: i32, bits: u32) -> Option<usize> {
        let at = (self.label_order(kind) << self.flag_count()) | bits as usize;
        self.dependency_forms.get(at).copied().flatten()
    }

    pub(super) fn group_form(&self, bits: u32) -> Option<usize> {
        self.group_forms.get(bits as usize).copied().flatten()
    }

    pub(super) fn bits_of(&self, spec: &Spec, records: &Records, at: i32) -> u32 {
        let flags = if records.kind_of(at) == self.shape().group {
            &self.group_flags
        } else {
            &self.shape().flags
        };
        flag_bits(spec, records, at, flags)
    }
}

pub(super) fn text_at(records: &Records, at: i32, field: usize) -> Option<&str> {
    records
        .symbol(at, field)
        .map(|symbol| records.resolve(symbol))
}

/// Flag bits in a caller's order of the flags, and in the spec's.
pub struct FlagOrder {
    to_spec: Vec<u32>,
    from_spec: Vec<u32>,
}

impl HeapBytes for FlagOrder {
    fn heap_bytes(&self) -> usize {
        self.to_spec.heap_bytes() + self.from_spec.heap_bytes()
    }
}

impl FlagOrder {
    /// None for a bit past the flags.
    pub fn to_spec(&self, bits: u32) -> Option<u32> {
        self.to_spec.get(bits as usize).copied()
    }

    pub fn from_spec(&self, bits: u32) -> u32 {
        self.from_spec[bits as usize]
    }
}
