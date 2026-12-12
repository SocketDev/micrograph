use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Mutex, MutexGuard};

use napi::bindgen_prelude::{AsyncTask, Buffer, Int32Array, Uint32Array};
use napi::{Env, Error, Status, Task};
use napi_derive::napi;

use micrograph::{
    Declared, Encoding, FlaggedOrder, LockfileGraph, LockfileWorkspace, Problem, Spec,
    extension_problems,
};

use crate::{NativeProblem, NativeSpec, failed, thrown};

fn invalid(message: String) -> Error {
    Error::new(Status::InvalidArg, message)
}

struct State {
    workspace: LockfileWorkspace<FlaggedOrder>,
    labels: usize,
    // A panic mid-call leaves the workspace half written.
    broken: bool,
}

/// `LockfileWorkspace` over contents of a label shifted left by the flag bits.
#[napi]
pub struct NativeLockfileWorkspace {
    state: Arc<Mutex<State>>,
    flags: u32,
}

fn locked(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn guarded<T>(state: &Mutex<State>, call: impl FnOnce(&mut State) -> T) -> napi::Result<T> {
    let mut state = locked(state);
    if state.broken {
        return Err(thrown(micrograph::Fail::Error(
            "The native lockfile encoder failed in an earlier call".into(),
        )));
    }
    match panic::catch_unwind(AssertUnwindSafe(|| call(&mut state))) {
        Ok(done) => Ok(done),
        Err(cause) => {
            state.broken = true;
            Err(failed("lockfile encoder", cause))
        }
    }
}

/// Each list's start in `values`, and one past the last.
fn lists(starts: &[u32], values: &[u32], what: &str) -> napi::Result<Vec<Vec<u32>>> {
    let ordered = starts.first() == Some(&0)
        && starts.windows(2).all(|pair| pair[0] <= pair[1])
        && starts
            .last()
            .is_some_and(|&last| last as usize == values.len());
    if !ordered {
        return Err(invalid(format!(
            "The {what} starts do not cover their values"
        )));
    }
    Ok(starts
        .windows(2)
        .map(|pair| values[pair[0] as usize..pair[1] as usize].to_vec())
        .collect())
}

fn within(positions: &[u32], size: usize, what: &str) -> napi::Result<()> {
    match positions
        .iter()
        .find(|&&position| position as usize >= size)
    {
        Some(position) => Err(invalid(format!("No position {position} for {what}"))),
        None => Ok(()),
    }
}

pub struct AddMemberTask {
    state: Arc<Mutex<State>>,
    graph: LockfileGraph,
    directs: Vec<Vec<u32>>,
    declarations: Vec<u32>,
    asked: Vec<u32>,
}

#[napi(object, object_from_js = false)]
pub struct NativeLockfileMember {
    pub groups: Uint32Array,
    pub declaration_starts: Uint32Array,
    pub declarations: Uint32Array,
    /// The groups' answers for the asked positions, group after group.
    pub uses: Int32Array,
}

pub struct AddedMember {
    groups: Vec<u32>,
    declaration_starts: Vec<u32>,
    declarations: Vec<u32>,
    uses: Vec<i32>,
}

impl Task for AddMemberTask {
    type Output = AddedMember;
    type JsValue = NativeLockfileMember;

    fn compute(&mut self) -> napi::Result<AddedMember> {
        let AddMemberTask {
            state,
            graph,
            directs,
            declarations,
            asked,
        } = self;
        let added = guarded(state, |state| {
            state
                .workspace
                .add_member(graph, directs, declarations, asked)
        })?;
        let mut declaration_starts = vec![0];
        for ids in &added.declarations {
            declaration_starts
                .push(declaration_starts.last().copied().unwrap_or(0) + ids.len() as u32);
        }
        Ok(AddedMember {
            groups: added.groups,
            declaration_starts,
            declarations: added.declarations.concat(),
            uses: added.uses.concat(),
        })
    }

    fn resolve(&mut self, _: Env, added: AddedMember) -> napi::Result<NativeLockfileMember> {
        Ok(NativeLockfileMember {
            groups: added.groups.into(),
            declaration_starts: added.declaration_starts.into(),
            declarations: added.declarations.into(),
            uses: added.uses.into(),
        })
    }
}

pub struct FinishTask {
    state: Arc<Mutex<State>>,
    rank: Vec<u32>,
}

#[napi(object, object_from_js = false)]
pub struct NativeLockfileEncoding {
    pub contents: Int32Array,
    pub depends_on_starts: Uint32Array,
    pub depends_on: Uint32Array,
    pub dependency_of: Int32Array,
    pub direct_starts: Uint32Array,
    pub direct: Uint32Array,
    pub replacement_starts: Uint32Array,
    /// Each replacement's from, then its to.
    pub replacements: Uint32Array,
    pub unreached: Uint32Array,
}

fn flat<T: Copy>(lists: impl Iterator<Item = Vec<T>>) -> (Vec<u32>, Vec<T>) {
    let mut starts = vec![0];
    let mut values = Vec::new();
    for list in lists {
        values.extend(list);
        starts.push(values.len() as u32);
    }
    (starts, values)
}

impl Task for FinishTask {
    type Output = Encoding;
    type JsValue = NativeLockfileEncoding;

    fn compute(&mut self) -> napi::Result<Encoding> {
        let rank = std::mem::take(&mut self.rank);
        guarded(&self.state, |state| {
            state.workspace.order_mut().rank = rank;
            state.workspace.finish()
        })
    }

    fn resolve(&mut self, _: Env, encoding: Encoding) -> napi::Result<NativeLockfileEncoding> {
        let Encoding {
            contents,
            depends_on,
            dependency_of,
            groups,
            unreached,
        } = encoding;
        let (depends_on_starts, depends_on) = flat(depends_on.into_iter());
        let (direct_starts, direct) = flat(groups.iter().map(|group| group.direct.clone()));
        let (replacement_starts, replacements) = flat(groups.iter().map(|group| {
            group
                .replacements
                .iter()
                .flat_map(|&(from, to)| [from, to])
                .collect()
        }));
        Ok(NativeLockfileEncoding {
            contents: contents.into(),
            depends_on_starts: depends_on_starts.into(),
            depends_on: depends_on.into(),
            dependency_of: dependency_of.into(),
            direct_starts: direct_starts.into(),
            direct: direct.into(),
            replacement_starts: replacement_starts.into(),
            replacements: replacements.into(),
            unreached: unreached.into(),
        })
    }
}

#[napi]
impl NativeLockfileWorkspace {
    #[napi(constructor)]
    pub fn new(flags: u32) -> napi::Result<Self> {
        if flags > 30 {
            return Err(invalid(format!(
                "A content has no room for {flags} flag bits"
            )));
        }
        Ok(NativeLockfileWorkspace {
            state: Arc::new(Mutex::new(State {
                workspace: LockfileWorkspace::new(FlaggedOrder {
                    flags,
                    rank: Vec::new(),
                }),
                labels: 0,
                broken: false,
            })),
            flags,
        })
    }

    /// The labels' count: one past the highest label any content added names.
    #[napi(getter)]
    pub fn labels(&self) -> u32 {
        locked(&self.state).labels as u32
    }

    /// Reads the member's groups and declarations off the main thread; the
    /// arrays are copied first.
    #[napi(ts_return_type = "Promise<NativeLockfileMember>")]
    #[allow(clippy::too_many_arguments)]
    pub fn add_member(
        &self,
        contents: Int32Array,
        child_starts: Uint32Array,
        children: Uint32Array,
        direct_starts: Uint32Array,
        direct: Uint32Array,
        declarations: Uint32Array,
        asked: Uint32Array,
    ) -> napi::Result<AsyncTask<AddMemberTask>> {
        let size = contents.len();
        if let Some(content) = contents.iter().find(|&&content| content < 0) {
            return Err(invalid(format!("A content {content} is negative")));
        }
        let children_lists = lists(&child_starts, &children, "children")?;
        if children_lists.len() != size {
            return Err(invalid(format!(
                "{} children lists for {size} contents",
                children_lists.len()
            )));
        }
        within(&children, size, "a child")?;
        let directs = lists(&direct_starts, &direct, "direct")?;
        within(&direct, size, "a direct dependency")?;
        within(&declarations, size, "a declaration")?;
        within(&asked, size, "an asked position")?;
        let labels = contents
            .iter()
            .map(|&content| (content >> self.flags) as usize + 1)
            .max()
            .unwrap_or(0);
        {
            let mut state = locked(&self.state);
            state.labels = state.labels.max(labels);
        }
        Ok(AsyncTask::new(AddMemberTask {
            state: self.state.clone(),
            graph: LockfileGraph::new(contents.to_vec(), &children_lists),
            directs,
            declarations: declarations.to_vec(),
            asked: asked.to_vec(),
        }))
    }

    /// Encodes the workspace, labels ordered by `rank`, one per label.
    #[napi(ts_return_type = "Promise<NativeLockfileEncoding>")]
    pub fn finish(&self, rank: Uint32Array) -> napi::Result<AsyncTask<FinishTask>> {
        let labels = locked(&self.state).labels;
        if rank.len() < labels {
            return Err(invalid(format!("{} ranks for {labels} labels", rank.len())));
        }
        Ok(AsyncTask::new(FinishTask {
            state: self.state.clone(),
            rank: rank.to_vec(),
        }))
    }
}

#[napi(object)]
pub struct NativeOverlayPaths {
    pub name: String,
    pub subject: String,
    /// Each path's node positions, a level after another.
    pub paths: Int32Array,
}

pub struct ExtensionProblemsTask {
    spec: Arc<Spec>,
    document: Buffer,
    overlays: Vec<(String, String, Vec<i32>)>,
}

impl Task for ExtensionProblemsTask {
    type Output = Vec<Problem>;
    type JsValue = Vec<NativeProblem>;

    fn compute(&mut self) -> napi::Result<Vec<Problem>> {
        let ExtensionProblemsTask {
            spec,
            document,
            overlays,
        } = self;
        let declared = |name: &str| {
            let (_, subject, paths) = overlays.iter().find(|(known, ..)| known == name)?;
            let subject = spec.subject(subject)?;
            Some(Declared {
                levels: subject.levels.iter().map(|level| level.kind()).collect(),
                paths,
            })
        };
        match panic::catch_unwind(AssertUnwindSafe(|| {
            extension_problems(spec, document, declared)
        })) {
            Ok(done) => done.map_err(thrown),
            Err(cause) => Err(failed("validator", cause)),
        }
    }

    fn resolve(&mut self, _: Env, problems: Vec<Problem>) -> napi::Result<Vec<NativeProblem>> {
        Ok(problems.into_iter().map(NativeProblem::from).collect())
    }
}

/// The spec's extensions on a document's JSON text, given the paths of the
/// overlays they read, past the spec's own rules, on the threadpool.
#[napi(ts_return_type = "Promise<NativeProblem[]>")]
pub fn extension_problems_of(
    spec: &NativeSpec,
    document: Buffer,
    overlays: Vec<NativeOverlayPaths>,
) -> AsyncTask<ExtensionProblemsTask> {
    AsyncTask::new(ExtensionProblemsTask {
        spec: spec.spec.clone(),
        document,
        overlays: overlays
            .into_iter()
            .map(|overlay| (overlay.name, overlay.subject, overlay.paths.to_vec()))
            .collect(),
    })
}
