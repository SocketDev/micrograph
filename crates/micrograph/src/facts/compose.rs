use crate::facts::build::{BNode, BWord, Builder, Term};
use crate::facts::cover::Universe;
use crate::facts::model::{Document, Place, PredicateId, Sort};
use crate::facts::predicates::GROUP;
use crate::work::{Done, Work};

/// The union of the documents' facts, nodes merged by §5; equal graphs are one.
pub fn compose(documents: &[&Document], work: &mut Work) -> Done<Document> {
    let mut builder = Builder::new(work);
    for document in documents {
        add(&mut builder, document, &[])?;
    }
    builder.finish(work)
}

/// `document` as if it stated no fact of the graph predicates `omitted`.
pub(crate) fn without(
    document: &Document,
    omitted: &[PredicateId],
    work: &mut Work,
) -> Done<Document> {
    let mut builder = Builder::new(work);
    add(&mut builder, document, omitted)?;
    builder.finish(work)
}

fn add(builder: &mut Builder, document: &Document, omitted: &[PredicateId]) -> Done<()> {
    let predicates = (0..document.predicates.len() as u32)
        .map(|predicate| builder.declare_from(document, predicate))
        .collect::<Done<Vec<_>>>()?;
    let words = document
        .words
        .iter()
        .map(|text| builder.word(text))
        .collect::<Done<Vec<BWord>>>()?;
    let mut nodes = Vec::with_capacity((document.dependencies + document.groups) as usize);
    for _ in 0..document.dependencies {
        nodes.push(builder.dependency()?);
    }
    for _ in 0..document.groups {
        nodes.push(builder.group()?);
    }
    let mut terms: Vec<Term> = Vec::new();
    let mut expander = document.expander();
    for (predicate, declared) in document.predicates.iter().enumerate() {
        if declared.place != Place::Define {
            continue;
        }
        let mut stated = Ok(());
        expander.each_fact(document.define(predicate as u32), |tuple| {
            if stated.is_err() {
                return;
            }
            terms.clear();
            terms.extend(
                declared
                    .columns
                    .iter()
                    .zip(tuple)
                    .map(|(sort, &number)| term(document, sort, number, &words, &nodes, &[])),
            );
            stated = builder.define(predicates[predicate], &terms);
        });
        stated?;
    }
    for graph in document.graphs() {
        let mut staged = builder.graph();
        let workspaces: Vec<u32> = (0..graph.workspaces())
            .map(|_| staged.workspace())
            .collect();
        for (predicate, relation) in graph.relations() {
            if omitted.contains(&predicate) {
                continue;
            }
            let declared = &document.predicates[predicate as usize];
            let predicate = predicates[predicate as usize];
            let to_term = |(sort, &number): (&Sort, &u32)| {
                term(document, sort, number, &words, &nodes, &workspaces)
            };
            let kept = relation
                .covered()
                .filter(|cover| cover.universe != Universe::Members || !omitted.contains(&GROUP));
            let Some(cover) = kept else {
                let mut stated = Ok(());
                expander.each_fact(relation, |tuple| {
                    if stated.is_err() {
                        return;
                    }
                    terms.clear();
                    terms.extend(declared.columns.iter().zip(tuple).map(to_term));
                    stated = staged.state(predicate, &terms);
                });
                stated?;
                continue;
            };
            for tuples in [relation.stated(), cover.tuples] {
                let covering = tuples.width() < declared.columns.len();
                for row in 0..tuples.len() {
                    let mut numbers = tuples.tuple(row);
                    terms.clear();
                    for (column, sort) in declared.columns.iter().enumerate() {
                        terms.push(if covering && column == cover.omitted {
                            Term::Every
                        } else {
                            let number = numbers.next().expect("a column of the tuple");
                            to_term((sort, &number))
                        });
                    }
                    staged.state(predicate, &terms)?;
                }
            }
        }
    }
    Ok(())
}

fn term<'d>(
    document: &'d Document,
    sort: &Sort,
    number: u32,
    words: &[BWord],
    nodes: &[BNode],
    workspaces: &[u32],
) -> Term<'d> {
    match sort {
        Sort::Word => Term::Word(words[number as usize]),
        Sort::Dependency | Sort::Group => Term::Node(nodes[number as usize]),
        Sort::Workspace => Term::Workspace(workspaces[number as usize]),
        Sort::Union(_) => {
            let (plain, number) = sort.split(number);
            let number = match plain {
                Sort::Group => document.dependencies + number,
                _ => number,
            };
            term(document, plain, number, words, nodes, workspaces)
        }
        Sort::Value(_) => Term::Stored(document, number),
    }
}
