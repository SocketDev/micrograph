use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use napi::bindgen_prelude::{Buffer, ToNapiValue};
use napi::{Env, Error, JsDeferred, JsValue, Status, Task, sys};
use napi_derive::napi;

use micrograph::{
    Beneath, DocumentText, Drawn, Fail, HeapBytes, Held, Imported, Loaded, MacrographRefused,
    MacrographText, Memory, OverlayTreeMeter, Refusal, Registry, Spec, Store, lay_out_macrograph,
};

use crate::copied::Copied;
use crate::held::{Bound, NativeHeld, unbroken_values};
use crate::loaded::{self, NativeLoaded};
use crate::overlay::{NativeRegistry, registries};
use crate::pool::{Queued, leaving};
use crate::store::{Shared, unbroken};
use crate::{
    NativeSpec, NativeUnknown, closed as closed_error, draw_more, drawing, failed, locked,
    native_unknown, overlay_refused, thrown,
};

/// What a document's text read: a macrograph's micrograph and the parts its
/// reader skipped; or, for a micrograph, no document and its text if kept.
#[napi(object, object_from_js = false)]
#[expect(
    clippy::disallowed_types,
    reason = "handed to the host, never read from it"
)]
pub struct NativeImported {
    pub document: Option<Buffer>,
    pub micrograph: Option<Buffer>,
    pub unknown: Vec<NativeUnknown>,
}

type Taken = JsDeferred<(), fn(Env) -> napi::Result<()>>;

// A piece of text, and the promise its push settles once the reader takes it.
type Piece = (Vec<u8>, Taken);

fn taken(_: Env) -> napi::Result<()> {
    Ok(())
}

/// A document's text, given a piece at a time, read as `read_document` reads
/// it; `treeLimit`, the most dependencies it may read to find subjects.
#[napi]
pub struct NativeTextReader {
    pieces: Mutex<Option<Sender<Piece>>>,
    task: Mutex<Option<ImportTask>>,
    tree_reads: Arc<AtomicU64>,
}

#[napi]
pub fn text_reader(
    spec: &NativeSpec,
    registry: &NativeRegistry,
    built_ins: &NativeRegistry,
    drop_unknown: bool,
    tree_limit: Option<f64>,
    keep: bool,
) -> napi::Result<NativeTextReader> {
    let (pieces, given) = mpsc::channel();
    let tree_reads = Arc::new(AtomicU64::new(0.0f64.to_bits()));
    Ok(NativeTextReader {
        pieces: Mutex::new(Some(pieces)),
        task: Mutex::new(Some(ImportTask {
            spec: spec.spec.clone(),
            registries: registries(&spec.spec, registry, built_ins),
            given: Some(given),
            drop_unknown,
            tree_limit: tree_limit.unwrap_or(f64::INFINITY),
            keep,
            tree_reads: tree_reads.clone(),
        })),
        tree_reads,
    })
}

#[napi]
impl NativeTextReader {
    /// Reads the text as it is given, on a thread of its own; once only.
    #[napi(ts_return_type = "Promise<NativeImported>")]
    pub fn read(&self) -> napi::Result<Queued<ImportTask>> {
        let task = locked(&self.task)
            .take()
            .ok_or_else(|| thrown(Fail::Error("The text is read already".into())))?;
        Ok(Queued::alone(task))
    }

    /// Gives the next piece of the text; settles once the reader takes it.
    #[napi(ts_return_type = "Promise<void>")]
    pub fn push(&self, piece: Copied<u8>) -> Pushed {
        Pushed {
            piece: piece.into_vec(),
            pieces: locked(&self.pieces).clone(),
        }
    }

    /// Ends the text.
    #[napi]
    pub fn end(&self) {
        locked(&self.pieces).take();
    }

    /// The dependencies read to compare a macrograph with the one its graph
    /// writes, once read, whether or not it was refused.
    #[napi]
    pub fn tree_reads(&self) -> f64 {
        f64::from_bits(self.tree_reads.load(Ordering::Acquire))
    }
}

pub struct Pushed {
    piece: Vec<u8>,
    pieces: Option<Sender<Piece>>,
}

impl ToNapiValue for Pushed {
    unsafe fn to_napi_value(raw: sys::napi_env, pushed: Self) -> napi::Result<sys::napi_value> {
        let env = Env::from_raw(raw);
        let (deferred, promise) = env.create_deferred::<(), fn(Env) -> napi::Result<()>>()?;
        let unread = match pushed.pieces {
            Some(pieces) => pieces
                .send((pushed.piece, deferred))
                .err()
                .map(|unread| unread.0.1),
            None => Some(deferred),
        };
        if let Some(deferred) = unread {
            deferred.resolve(taken);
        }
        Ok(promise.raw())
    }
}

// The pieces given, read in order; the text ends once they end, or its JS
// thread does. It draws all it has read, standing for the text kept or the
// store filled until the read ends and what they hold is known.
struct Given {
    pieces: Receiver<Piece>,
    piece: Vec<u8>,
    at: usize,
    drawn: Drawn,
    short: Option<Error>,
}

impl Given {
    fn drawn(&mut self, piece: &[u8]) -> io::Result<()> {
        draw_more(&mut self.drawn, piece.len()).map_err(|short| {
            self.short = Some(short);
            no_room()
        })
    }
}

fn no_room() -> io::Error {
    io::Error::other("The engine has no memory for the text")
}

impl io::Read for Given {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.short.is_some() {
            return Err(no_room());
        }
        while self.at == self.piece.len() {
            match self.pieces.recv_timeout(Duration::from_millis(50)) {
                Ok((piece, taken)) => {
                    taken.resolve(self::taken);
                    self.drawn(&piece)?;
                    self.piece = piece;
                    self.at = 0;
                }
                Err(RecvTimeoutError::Timeout) if !leaving() => {}
                Err(_) => return Ok(0),
            }
        }
        let read = into.len().min(self.piece.len() - self.at);
        into[..read].copy_from_slice(&self.piece[self.at..self.at + read]);
        self.at += read;
        Ok(read)
    }
}

pub struct ImportTask {
    spec: Arc<Spec>,
    registries: napi::Result<(Arc<Registry>, Arc<Registry>)>,
    given: Option<Receiver<Piece>>,
    drop_unknown: bool,
    tree_limit: f64,
    keep: bool,
    tree_reads: Arc<AtomicU64>,
}

impl ImportTask {
    fn import(&mut self) -> napi::Result<Text> {
        let pieces = self
            .given
            .take()
            .ok_or_else(|| thrown(Fail::Error("The text is read already".into())))?;
        let mut given = Given {
            pieces,
            piece: Vec::new(),
            at: 0,
            drawn: Memory::engine().none(),
            short: None,
        };
        let (registry, built_ins) = std::mem::replace(
            &mut self.registries,
            Err(thrown(Fail::Error("The text is read already".into()))),
        )?;
        let mut store = Store::new(self.spec.clone());
        let mut held =
            Held::new(&registry, built_ins).map_err(|problem| thrown(Fail::Error(problem)))?;
        let mut tree_reads = 0.0;
        let read = micrograph::read_document(
            &mut given,
            self.keep,
            &mut store,
            &mut held,
            self.drop_unknown,
            self.tree_limit,
            &mut tree_reads,
        );
        self.tree_reads
            .store(tree_reads.to_bits(), Ordering::Release);
        if let Some(short) = given.short.take() {
            return Err(short);
        }
        let read = read.map_err(macrograph_refused)?;
        let held = match &read {
            DocumentText::Micrograph(kept) => kept.heap_bytes(),
            DocumentText::Macrograph(imported) => store.held_bytes() + imported.document.len(),
        };
        given.drawn.resize("An import", held).map_err(drawing)?;
        match read {
            DocumentText::Micrograph(kept) => Ok(Text::Micrograph(kept)),
            DocumentText::Macrograph(imported) => Ok(Text::Macrograph(imported)),
        }
    }
}

pub enum Text {
    Micrograph(Option<Vec<u8>>),
    Macrograph(Imported),
}

fn macrograph_refused(refused: MacrographRefused) -> Error {
    match refused {
        MacrographRefused::Macrograph { rule, message } => Error::new(
            Status::GenericFailure,
            format!("macrograph:{rule}\n{message}"),
        ),
        MacrographRefused::Read(refusal) => overlay_refused(refusal),
    }
}

impl Task for ImportTask {
    type Output = Text;
    type JsValue = NativeImported;

    fn compute(&mut self) -> napi::Result<Text> {
        match panic::catch_unwind(AssertUnwindSafe(|| self.import())) {
            Ok(imported) => imported,
            Err(cause) => Err(failed("macrograph reader", cause)),
        }
    }

    #[expect(
        clippy::disallowed_types,
        reason = "handed to the host, never read from it"
    )]
    fn resolve(&mut self, _: Env, imported: Text) -> napi::Result<NativeImported> {
        Ok(match imported {
            Text::Micrograph(kept) => NativeImported {
                document: None,
                micrograph: kept.map(Buffer::from),
                unknown: Vec::new(),
            },
            Text::Macrograph(imported) => NativeImported {
                document: Some(imported.document.into_bytes().into()),
                micrograph: None,
                unknown: native_unknown(&imported.skipped),
            },
        })
    }
}

/// The macrograph of a store and the values held on it, and those of
/// `loaded` where none held stand for them, as text to read in pieces.
/// `overlays` pairs each written overlay with its index in `loaded`'s;
/// `treeLimit`, the most dependencies it may read to find subjects.
#[napi(ts_return_type = "Promise<NativeMacrograph>")]
pub fn macrograph_of(
    held: &NativeHeld,
    loaded: Option<&NativeLoaded>,
    overlays: Vec<u32>,
    tree_limit: Option<f64>,
) -> napi::Result<Queued<MacrographTask>> {
    Ok(Queued::new(MacrographTask {
        store: held.store.clone(),
        bound: held.bound.clone(),
        overlays: held.paired(loaded, &overlays)?,
        loaded: loaded.filter(|_| !overlays.is_empty()).cloned(),
        tree_limit: tree_limit.unwrap_or(f64::INFINITY),
    }))
}

/// A JSON value's text laid out as a macrograph is (§3a).
#[napi(catch_unwind)]
pub fn lay_out_macrograph_text(text: String) -> napi::Result<String> {
    lay_out_macrograph(&text).map_err(overlay_refused)
}

pub struct MacrographTask {
    store: Shared,
    bound: Arc<Mutex<Bound>>,
    loaded: Option<NativeLoaded>,
    overlays: Vec<(usize, usize)>,
    tree_limit: f64,
}

type Members = Vec<(String, Option<u32>)>;

// The text begun, the trees it read, and its own members with their lengths.
fn begin(
    held: &mut Held,
    store: &mut Store,
    meter: OverlayTreeMeter,
    mut loaded: Option<(&mut loaded::Bound, &[(usize, usize)])>,
) -> Result<(MacrographText, f64, Members), Refusal> {
    let beneath = loaded.as_mut().map(|(read, overlays)| Beneath {
        loaded: &mut read.loaded,
        numbering: &read.numbering,
        overlays,
    });
    let (mut text, reads) = held.macrograph(store, meter, beneath, None)?;
    let members = text
        .members()
        .into_iter()
        .map(|name| {
            let loaded = loaded.as_mut().map(|(read, _)| &mut read.loaded);
            let length = text.length(held, loaded, &name)?;
            Ok((name, length.map(|length| length as u32)))
        })
        .collect::<Result<_, Refusal>>()?;
    Ok((text, reads, members))
}

pub struct Begun {
    text: MacrographText,
    reads: f64,
    members: Members,
    size: usize,
    cuts: usize,
    revision: u64,
}

impl Task for MacrographTask {
    type Output = Begun;
    type JsValue = NativeMacrograph;

    fn compute(&mut self) -> napi::Result<Begun> {
        let mut store = locked(&self.store);
        unbroken(&store)?;
        if let Some(loaded) = &self.loaded {
            loaded.intact_in(&store, None)?;
        }
        let mut bound = locked(&self.bound);
        unbroken_values(&bound)?;
        let held = &mut bound.held;
        let meter = OverlayTreeMeter::new(self.tree_limit);
        let written = &mut store.store;
        let mut read_bound = self.loaded.as_ref().map(|loaded| locked(&loaded.bound));
        let loaded = self.loaded.as_ref().zip(read_bound.as_deref_mut());
        let (text, reads, members) = guarded(loaded, |read| {
            begin(
                held,
                written,
                meter,
                read.map(|read| (read, &self.overlays[..])),
            )
        })?;
        Ok(Begun {
            text,
            reads,
            members,
            size: store.store.size(),
            cuts: store.store.cuts(),
            revision: bound.revision,
        })
    }

    fn resolve(&mut self, _: Env, begun: Begun) -> napi::Result<NativeMacrograph> {
        Ok(NativeMacrograph {
            store: self.store.clone(),
            bound: self.bound.clone(),
            loaded: self.loaded.clone(),
            size: begun.size,
            cuts: begun.cuts,
            revision: begun.revision,
            reads: begun.reads,
            members: begun.members,
            text: Arc::new(Mutex::new(Some(begun.text))),
            closed: Arc::new(AtomicBool::new(false)),
        })
    }
}

/// A macrograph's text, read a piece at a time while the values it writes
/// stay as they were.
#[napi]
pub struct NativeMacrograph {
    store: Shared,
    bound: Arc<Mutex<Bound>>,
    loaded: Option<NativeLoaded>,
    size: usize,
    cuts: usize,
    revision: u64,
    reads: f64,
    members: Members,
    // None once a read failed, leaving the rest torn, or once closed.
    text: Arc<Mutex<Option<MacrographText>>>,
    closed: Arc<AtomicBool>,
}

impl NativeMacrograph {
    fn task(&self, read: Read) -> Queued<MacrographPieceTask> {
        Queued::new(MacrographPieceTask {
            store: self.store.clone(),
            bound: self.bound.clone(),
            loaded: self.loaded.clone(),
            size: self.size,
            cuts: self.cuts,
            revision: self.revision,
            text: self.text.clone(),
            closed: self.closed.clone(),
            read,
        })
    }
}

// A read of the text, under the store's lock, then the values', the loaded
// overlays', and the text's.
fn reading<T>(
    store: &Shared,
    bound: &Mutex<Bound>,
    loaded: Option<&NativeLoaded>,
    (size, cuts, revision): (usize, usize, u64),
    text: &Mutex<Option<MacrographText>>,
    closed: &AtomicBool,
    read: impl FnOnce(&mut MacrographText, &mut Held, Option<&mut Loaded>) -> Result<T, Refusal>,
) -> napi::Result<T> {
    let store = locked(store);
    unbroken(&store)?;
    if !store.store.intact(cuts, size) {
        return Err(thrown(Fail::Error(
            "The store dropped nodes the text writes".into(),
        )));
    }
    let mut bound = locked(bound);
    unbroken_values(&bound)?;
    if bound.revision != revision {
        return Err(thrown(Fail::Error(
            "The overlay values changed since the text began".into(),
        )));
    }
    let mut read_bound = loaded.map(|loaded| locked(&loaded.bound));
    let mut slot = locked(text);
    if closed.load(Ordering::Acquire) {
        return Err(closed_error("text"));
    }
    let Some(text) = slot.as_mut() else {
        return Err(thrown(Fail::Error(
            "The text failed in an earlier read".into(),
        )));
    };
    let held = &mut bound.held;
    let answer = guarded(loaded.zip(read_bound.as_deref_mut()), |bound| {
        read(text, held, bound.map(|bound| &mut bound.loaded))
    });
    // A failed read may have written part of a line, so the rest would be torn.
    if answer.is_err() {
        *slot = None;
    }
    answer
}

// A read under `loaded`'s guard, which a panic leaves broken; without it,
// a panic leaves the store and values whole, as neither changes but by caching.
fn guarded<T>(
    loaded: Option<(&NativeLoaded, &mut Option<loaded::Bound>)>,
    read: impl FnOnce(Option<&mut loaded::Bound>) -> Result<T, Refusal>,
) -> napi::Result<T> {
    match loaded {
        Some((loaded, bound)) => loaded.read_bound(bound, |bound| read(Some(bound))),
        None => match panic::catch_unwind(AssertUnwindSafe(|| read(None))) {
            Ok(answer) => answer.map_err(overlay_refused),
            Err(cause) => Err(failed("macrograph writer", cause)),
        },
    }
}

enum Read {
    Next(usize),
    Json(String, Option<usize>),
}

#[napi]
impl NativeMacrograph {
    /// The dependencies read to find the subjects of its values.
    #[napi]
    pub fn tree_reads(&self) -> f64 {
        self.reads
    }

    /// The names of the macrograph's own members, in order.
    #[napi]
    pub fn members(&self) -> Vec<String> {
        self.members.iter().map(|(name, _)| name.clone()).collect()
    }

    /// How many elements the macrograph's member `name` lists; null for no list.
    #[napi]
    pub fn length(&self, name: String) -> Option<u32> {
        self.members
            .iter()
            .find(|(known, _)| *known == name)
            .and_then(|&(_, length)| length)
    }

    /// The macrograph's member `name`, or its element `at`, as `JSON.stringify`
    /// writes it; null where it has no such member or element.
    #[napi(ts_return_type = "Promise<string | null>")]
    pub fn json(&self, name: String, at: Option<u32>) -> Queued<MacrographPieceTask> {
        self.task(Read::Json(name, at.map(|at| at as usize)))
    }

    /// The next `size` UTF-16 code units, one fewer where a surrogate pair
    /// would straddle the end, or the rest; null past the end.
    #[napi(ts_return_type = "Promise<string | null>")]
    pub fn next(&self, size: u32) -> Queued<MacrographPieceTask> {
        self.task(Read::Next(size as usize))
    }

    /// Drops what is left to write; every later read refuses.
    #[napi]
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        locked(&self.text).take();
    }
}

pub struct MacrographPieceTask {
    store: Shared,
    bound: Arc<Mutex<Bound>>,
    loaded: Option<NativeLoaded>,
    size: usize,
    cuts: usize,
    revision: u64,
    text: Arc<Mutex<Option<MacrographText>>>,
    closed: Arc<AtomicBool>,
    read: Read,
}

impl Task for MacrographPieceTask {
    type Output = Option<String>;
    type JsValue = Option<String>;

    fn compute(&mut self) -> napi::Result<Option<String>> {
        reading(
            &self.store,
            &self.bound,
            self.loaded.as_ref(),
            (self.size, self.cuts, self.revision),
            &self.text,
            &self.closed,
            |text, held, loaded| match &self.read {
                Read::Next(units) => text.next(held, loaded, *units),
                Read::Json(name, at) => text.json(held, loaded, name, *at),
            },
        )
    }

    fn resolve(&mut self, _: Env, piece: Option<String>) -> napi::Result<Option<String>> {
        Ok(piece)
    }
}
