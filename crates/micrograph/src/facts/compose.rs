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
    let mut kept: Vec<usize> = Vec::with_capacity(composed.graphs.len());
    for at in 0..composed.graphs.len() {
        if !kept
            .iter()
            .any(|&earlier| same_graph(&composed, earlier, at))
        {
            kept.push(at);
        }
    }
    if kept.len() < composed.graphs.len() {
        let mut graphs: Vec<Option<_>> = composed.graphs.into_iter().map(Some).collect();
        composed.graphs = kept
            .into_iter()
            .map(|at| graphs[at].take().expect("each graph once"))
            .collect();
    }
    Ok(composed)
}

fn same_graph(document: &Document, x: usize, y: usize) -> bool {
    let (x, y) = (&document.graphs[x], &document.graphs[y]);
    x.workspaces == y.workspaces
        && x.relations.len() == y.relations.len()
        && x.relations
            .iter()
            .zip(&y.relations)
            .all(|((p, a), (q, b))| p == q && a.columns == b.columns)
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
    for (predicate, declared) in document.predicates.iter().enumerate() {
        if declared.place != Place::Define {
            continue;
        }
        let relation = document.define(predicate as u32);
        for at in 0..relation.len() {
            terms.clear();
            for (column, sort) in declared.columns.iter().enumerate() {
                terms.push(term(
                    document,
                    sort,
                    relation.column(column)[at],
                    &words,
                    &nodes,
                    &[],
                ));
            }
            builder.define(predicates[predicate], &terms)?;
        }
    }
    for graph in &document.graphs {
        let mut staged = builder.graph();
        let workspaces: Vec<u32> = (0..graph.workspaces).map(|_| staged.workspace()).collect();
        for (predicate, relation) in graph.relations() {
            let declared = &document.predicates[predicate as usize];
            for at in 0..relation.len() {
                terms.clear();
                for (column, sort) in declared.columns.iter().enumerate() {
                    terms.push(term(
                        document,
                        sort,
                        relation.column(column)[at],
                        &words,
                        &nodes,
                        &workspaces,
                    ));
                }
                staged.state(predicates[predicate as usize], &terms)?;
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
        Sort::Dependency | Sort::Group | Sort::Node => Term::Node(nodes[number as usize]),
        Sort::Workspace => Term::Workspace(workspaces[number as usize]),
        Sort::Value(_) => Term::Stored(document, number),
    }
}
