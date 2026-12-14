use crate::facts::{Document, Sort, Union, Value};
use crate::query::facts::plan::VSort;
use crate::util::bytes::HeapBytes;
use crate::util::js::compare_code_units;
use crate::work::{Done, Work, error};

/// How the engine numbers terms: words, dependencies and groups by the document's
/// numbers, workspaces across graphs in graph order, values by their canonical JSON.
/// Values the document already holds in that order keep their ids, with no maps.
pub struct Space {
    pub dependencies: u32,
    pub groups: u32,
    pub words: u32,
    pub values: u32,
    /// Per graph, its first workspace's number; then their count.
    pub workspace_starts: Vec<u32>,
    value_rank: Vec<u32>,
    rank_value: Vec<u32>,
}

impl HeapBytes for Space {
    fn heap_bytes(&self) -> usize {
        self.workspace_starts.heap_bytes()
            + self.value_rank.heap_bytes()
            + self.rank_value.heap_bytes()
    }
}

impl Space {
    pub fn new(document: &Document, work: &mut Work) -> Done<Space> {
        let mut workspace_starts = Vec::with_capacity(document.graphs().len() + 1);
        let mut total: u64 = 0;
        for graph in document.graphs() {
            workspace_starts.push(total as u32);
            total += u64::from(graph.workspaces());
        }
        workspace_starts.push(total as u32);
        let nodes = u64::from(document.dependencies()) + u64::from(document.groups());
        if total.max(nodes) >= i32::MAX as u64 || document.values().len() >= u32::MAX as usize {
            return error("The document has more terms of a sort than the engine numbers");
        }
        let values = document.values();
        work.steps(values.len())?;
        for at in 0..values.len() as u32 {
            if let Value::Number(text) = values.get(at)
                && text.parse::<serde_json::Number>().is_err()
            {
                return error(format!("The engine cannot write the number {text}"));
            }
        }
        let (mut previous, mut text) = (String::new(), String::new());
        let mut ordered = true;
        for at in 0..values.len() as u32 {
            text.clear();
            values.write_canonical(at, &mut text);
            if at > 0 && !compare_code_units(&previous, &text).is_lt() {
                ordered = false;
                break;
            }
            std::mem::swap(&mut previous, &mut text);
        }
        drop((previous, text));
        let (mut value_rank, mut rank_value) = (Vec::new(), Vec::new());
        if !ordered {
            let texts: Vec<String> = (0..values.len() as u32)
                .map(|at| values.canonical(at))
                .collect();
            rank_value = (0..values.len() as u32).collect();
            rank_value.sort_by(|&x, &y| compare_code_units(&texts[x as usize], &texts[y as usize]));
            value_rank = vec![0; rank_value.len()];
            for (rank, &value) in rank_value.iter().enumerate() {
                value_rank[value as usize] = rank as u32;
            }
        }
        Ok(Space {
            dependencies: document.dependencies(),
            groups: document.groups(),
            words: document.words().len() as u32,
            values: values.len() as u32,
            workspace_starts,
            value_rank,
            rank_value,
        })
    }

    /// The engine's number of a term a fact of graph `graph` holds as `raw`.
    pub fn term(&self, sort: &VSort, graph: usize, raw: u32) -> u32 {
        match sort {
            VSort::Workspace => self.workspace_starts[graph] + raw,
            VSort::Value(_) => self.value_rank.get(raw as usize).copied().unwrap_or(raw),
            VSort::Union(union) => {
                let (sort, number) = union.split(u128::from(raw));
                let number = match sort {
                    Sort::Workspace => self.workspace_starts[graph] + number as u32,
                    _ => number as u32,
                };
                Self::joined(*union, sort, number)
            }
            _ => raw,
        }
    }

    // A union's term is `n·k + j`, `n` its number in its own sort as answers write it
    // (a workspace's across graphs), so a union's terms ascend as they are written.
    fn joined(union: Union, sort: &Sort, number: u32) -> u32 {
        u32::try_from(
            union
                .join(sort, u128::from(number))
                .expect("a sort of the union"),
        )
        .expect("a union term below 2^32")
    }

    /// Term `term` of sort `from` as a term of `to`, if it is one.
    pub fn narrow(&self, from: &VSort, to: &VSort, term: u32) -> Option<u32> {
        if from.same(to) {
            return Some(term);
        }
        let (sort, number) = match from {
            VSort::Union(union) => {
                let (sort, number) = union.split(u128::from(term));
                (sort, number as u32)
            }
            single => (single.term_sort()?, term - self.first(single)),
        };
        match to {
            VSort::Union(union) => u32::try_from(union.join(sort, u128::from(number))?).ok(),
            single => single
                .term_sort()
                .filter(|known| known.same(sort))
                .map(|_| number + self.first(single)),
        }
    }

    /// Whether every term of `union` has a number below 2^32.
    pub fn numbers(&self, union: Union) -> bool {
        union.sorts().all(|sort| {
            union
                .join(sort, u128::from(self.count(sort)))
                .is_some_and(|past| past <= u128::from(u32::MAX))
        })
    }

    /// Whether `term` names a term of `sort`; a union's numbers have gaps.
    pub fn holds(&self, sort: &VSort, term: u32) -> bool {
        match sort {
            VSort::Union(union) => {
                let (sort, number) = union.split(u128::from(term));
                number < u128::from(self.count(sort))
            }
            _ => term >= self.first(sort) && term < self.below(sort),
        }
    }

    fn count(&self, sort: &Sort) -> u32 {
        match sort {
            Sort::Word => self.words,
            Sort::Dependency => self.dependencies,
            Sort::Group => self.groups,
            Sort::Workspace => *self.workspace_starts.last().unwrap_or(&0),
            Sort::Union(_) | Sort::Value(_) => unreachable!("a term sort"),
        }
    }

    pub fn value(&self, term: u32) -> u32 {
        self.rank_value.get(term as usize).copied().unwrap_or(term)
    }

    /// Every term of a sort is below this.
    pub fn below(&self, sort: &VSort) -> u32 {
        match sort {
            VSort::Word => self.words,
            VSort::Dependency => self.dependencies,
            VSort::Group => self.dependencies + self.groups,
            VSort::Union(union) => union
                .sorts()
                .map(|sort| Self::joined(*union, sort, self.count(sort)))
                .max()
                .unwrap_or(0),
            VSort::Workspace => *self.workspace_starts.last().unwrap_or(&0),
            VSort::Graph => self.workspace_starts.len().saturating_sub(1) as u32,
            VSort::Value(_) => self.values,
        }
    }

    /// The first term of a sort, where it does not start at 0.
    pub fn first(&self, sort: &VSort) -> u32 {
        match sort {
            VSort::Group => self.dependencies,
            _ => 0,
        }
    }

    /// A workspace's graph and its number there.
    pub fn workspace(&self, term: u32) -> (u32, u32) {
        let graph = self
            .workspace_starts
            .partition_point(|&start| start <= term)
            - 1;
        (graph as u32, term - self.workspace_starts[graph])
    }

    pub fn graphs(&self) -> usize {
        self.workspace_starts.len() - 1
    }
}
