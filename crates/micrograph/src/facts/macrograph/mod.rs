mod read;
#[cfg(test)]
mod tests;
mod write;

pub use read::{read, read_from};
pub use write::write;

use crate::facts::codec::{DeclarationKeys, numbered};
use crate::facts::model::{Place, Predicate, PredicateId, Sort};

const WORKSPACES: &str = "workspaces";
const MEMBERS: &str = "members";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Nest {
    Dependency,
    Group,
    Node,
    Graph,
    Workspace,
    Member,
}

impl Nest {
    fn of(predicate: &Predicate) -> Nest {
        let columns = &predicate.columns;
        match (predicate.place, columns.first(), columns.get(1)) {
            (Place::Define, Some(Sort::Dependency), _) => Nest::Dependency,
            (Place::Define, Some(Sort::Group), _) => Nest::Group,
            (Place::Define, _, _) => Nest::Node,
            (Place::Graph, Some(Sort::Workspace), Some(Sort::Word)) => Nest::Member,
            (Place::Graph, Some(Sort::Workspace), _) => Nest::Workspace,
            (Place::Graph, _, _) => Nest::Graph,
        }
    }

    fn holds(self, predicate: Nest) -> bool {
        self == predicate
            || (predicate == Nest::Node && matches!(self, Nest::Dependency | Nest::Group))
    }
}

fn sort_name(sort: &Sort) -> &'static str {
    match sort {
        Sort::Word => "word",
        Sort::Dependency => "dependency",
        Sort::Group => "group",
        Sort::Workspace => "workspace",
        Sort::Union(_) | Sort::Value(_) => unreachable!("a sort a union holds"),
    }
}

const DECLARATION_KEYS: DeclarationKeys = DeclarationKeys {
    block: "declarations",
    name: "name",
    columns: "columns",
    value: "value",
    uses: "uses",
};

/// Keys as the micrograph's, but by full name, and `name#i` also for a nest's
/// own member's name, so no key is ambiguous.
fn keys(
    predicates: &[Predicate],
    declared: &[(&str, Option<PredicateId>)],
) -> Vec<(String, Option<PredicateId>)> {
    let built_ins = predicates.iter().take_while(|predicate| predicate.built_in);
    let names: Vec<&str> = built_ins
        .clone()
        .map(|predicate| &*predicate.name)
        .chain(declared.iter().map(|&(name, _)| name))
        .collect();
    let count = built_ins.count();
    let ids = (0..count as PredicateId)
        .map(Some)
        .chain(declared.iter().map(|&(_, predicate)| predicate));
    names[..count]
        .iter()
        .map(|name| name.to_string())
        .chain(numbered(&names, |name| name == WORKSPACES || name == MEMBERS).skip(count))
        .zip(ids)
        .collect()
}
