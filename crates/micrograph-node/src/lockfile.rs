use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use napi::bindgen_prelude::{AsyncTask, Buffer, Int32Array, Uint32Array};
use napi::{Env, Error, Status, Task};
use napi_derive::napi;

use micrograph::{
    Declared, Encoding, LockfileGraph, LockfileWorkspace, Problem, Spec, extension_problems,
};

use crate::{NativeProblem, NativeSpec, failed, locked, starts_cover, thrown};

fn invalid(message: String) -> Error {
    Error::new(Status::InvalidArg, message)
}

struct State {
    workspace: LockfileWorkspace,
    // A panic mid-call leaves the workspace half written.
    broken: bool,
}

#[napi]
pub struct NativeLockfileWorkspace {
    state: Arc<Mutex<State>>,
    flags: u32,
    labels: AtomicUsize,
    running: Arc<AtomicBool>,
}

// Tasks take the state in whatever order the threadpool runs them, so a
// call is refused until the one before it has settled.
struct Running(Arc<AtomicBool>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl NativeLockfileWorkspace {
    fn start(&self) -> napi::Result<Running> {
        if self.running.swap(true, Ordering::Acquire) {
            return Err(Error::new(
                Status::GenericFailure,
                "The lockfile encoder is still running an earlier call".to_string(),
            ));
        }
        Ok(Running(self.running.clone()))
    }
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

fn covered(starts: &[u32], values: &[u32], what: &str) -> napi::Result<()> {
    if starts_cover(starts, values.len()) {
        Ok(())
    } else {
        Err(invalid(format!(
            "The {what} starts do not cover their values"
        )))
    }
}

fn lists(starts: &[u32], values: &[u32], what: &str) -> napi::Result<Vec<Vec<u32>>> {
    covered(starts, values, what)?;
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
    _running: Running,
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
            ..
        } = self;
        let added = guarded(state, |state| {
            state
                .workspace
                .add_member(graph, directs, declarations, asked)
        })?;
        let (declaration_starts, declarations) = flat(added.declarations.into_iter());
        Ok(AddedMember {
            groups: added.groups,
            declaration_starts,
            declarations,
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
    _running: Running,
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

pub struct FlatEncoding {
    contents: Vec<i32>,
    depends_on_starts: Vec<u32>,
    depends_on: Vec<u32>,
    dependency_of: Vec<i32>,
    direct_starts: Vec<u32>,
    direct: Vec<u32>,
    replacement_starts: Vec<u32>,
    replacements: Vec<u32>,
    unreached: Vec<u32>,
}

impl Task for FinishTask {
    type Output = FlatEncoding;
    type JsValue = NativeLockfileEncoding;

    fn compute(&mut self) -> napi::Result<FlatEncoding> {
        let Encoding {
            contents,
            depends_on,
            dependency_of,
            groups,
            unreached,
        } = guarded(&self.state, |state| state.workspace.finish(&self.rank))?;
        let (depends_on_starts, depends_on) = flat(depends_on.into_iter());
        let (replacement_starts, replacements) = flat(groups.iter().map(|group| {
            group
                .replacements
                .iter()
                .flat_map(|&(from, to)| [from, to])
                .collect()
        }));
        let (direct_starts, direct) = flat(groups.into_iter().map(|group| group.direct));
        Ok(FlatEncoding {
            contents,
            depends_on_starts,
            depends_on,
            dependency_of,
            direct_starts,
            direct,
            replacement_starts,
            replacements,
            unreached,
        })
    }

    fn resolve(&mut self, _: Env, encoding: FlatEncoding) -> napi::Result<NativeLockfileEncoding> {
        let FlatEncoding {
            contents,
            depends_on_starts,
            depends_on,
            dependency_of,
            direct_starts,
            direct,
            replacement_starts,
            replacements,
            unreached,
        } = encoding;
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
                workspace: LockfileWorkspace::new(flags),
                broken: false,
            })),
            flags,
            labels: AtomicUsize::new(0),
            running: Arc::new(AtomicBool::new(false)),
        })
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
        covered(&child_starts, &children, "children")?;
        if child_starts.len() != size + 1 {
            return Err(invalid(format!(
                "{} children lists for {size} contents",
                child_starts.len().saturating_sub(1)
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
        let running = self.start()?;
        self.labels.fetch_max(labels, Ordering::Relaxed);
        Ok(AsyncTask::new(AddMemberTask {
            state: self.state.clone(),
            _running: running,
            graph: LockfileGraph {
                contents: contents.to_vec(),
                child_start: child_starts.to_vec(),
                children: children.to_vec(),
            },
            directs,
            declarations: declarations.to_vec(),
            asked: asked.to_vec(),
        }))
    }

    /// Encodes the workspace, labels ordered by `rank`, one per label up to
    /// the highest any content added names.
    #[napi(ts_return_type = "Promise<NativeLockfileEncoding>")]
    pub fn finish(&self, rank: Uint32Array) -> napi::Result<AsyncTask<FinishTask>> {
        let labels = self.labels.load(Ordering::Relaxed);
        if rank.len() < labels {
            return Err(invalid(format!("{} ranks for {labels} labels", rank.len())));
        }
        let running = self.start()?;
        Ok(AsyncTask::new(FinishTask {
            state: self.state.clone(),
            _running: running,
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
    overlays: Vec<(String, String, Int32Array)>,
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
            Declared::of(spec, subject, paths)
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
) -> napi::Result<AsyncTask<ExtensionProblemsTask>> {
    if let Some(unknown) = overlays
        .iter()
        .find(|overlay| spec.spec.subject(&overlay.subject).is_none())
    {
        return Err(invalid(format!(
            "The spec names no subject {} for {}",
            unknown.subject, unknown.name
        )));
    }
    Ok(AsyncTask::new(ExtensionProblemsTask {
        spec: spec.spec.clone(),
        document,
        overlays: overlays
            .into_iter()
            .map(|overlay| (overlay.name, overlay.subject, overlay.paths))
            .collect(),
    }))
}
