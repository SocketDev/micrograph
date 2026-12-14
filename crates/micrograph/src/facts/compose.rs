use crate::facts::build::{BNode, BWord, Builder, Term};
use crate::facts::model::{Document, Place, Sort};
use crate::work::{Done, Work};

/// The union of the documents' facts, nodes merged by §5; equal graphs are one.
pub fn compose(documents: &[&Document], work: &mut Work) -> Done<Document> {
    let mut builder = Builder::new(work);
    for document in documents {
        add(&mut builder, document)?;
    }
    let mut composed = builder.finish(work)?;
    let count = composed.graphs().len();
    let mut kept: Vec<usize> = Vec::with_capacity(count);
    for at in 0..count {
        if !kept
            .iter()
            .any(|&earlier| same_graph(&composed, earlier, at))
        {
            kept.push(at);
        }
    }
    if kept.len() < count {
        composed.keep_graphs(&kept);
    }
    Ok(composed)
}

fn same_graph(document: &Document, x: usize, y: usize) -> bool {
    let (x, y) = (document.graph(x), document.graph(y));
    x.workspaces() == y.workspaces()
        && x.relations().count() == y.relations().count()
        && x.relations().zip(y.relations()).all(|((p, a), (q, b))| {
            p == q
                && a.len() == b.len()
                && a.stated() == b.stated()
                && a.covered().map(|cover| cover.tuples) == b.covered().map(|cover| cover.tuples)
        })
}

fn add(builder: &mut Builder, document: &Document) -> Done<()> {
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
            let declared = &document.predicates[predicate as usize];
            let mut stated = Ok(());
            expander.each_fact(relation, |tuple| {
                if stated.is_err() {
                    return;
                }
                terms.clear();
                terms.extend(declared.columns.iter().zip(tuple).map(|(sort, &number)| {
                    term(document, sort, number, &words, &nodes, &workspaces)
                }));
                stated = staged.state(predicates[predicate as usize], &terms);
            });
            stated?;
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
        Sort::Union(union) => {
            let (sort, number) = union.split(u128::from(number));
            let number = number as u32
                + match sort {
                    Sort::Group => document.dependencies,
                    _ => 0,
                };
            term(document, sort, number, words, nodes, workspaces)
        }
        Sort::Value(_) => Term::Stored(document, number),
    }
}
