use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::Instant;

#[expect(
    clippy::disallowed_types,
    reason = "handed to the host, never read from it"
)]
use napi::bindgen_prelude::Buffer;
use napi::bindgen_prelude::Utf16String;
use napi::{Env, Task};
use napi_derive::napi;

use micrograph::facts::Document;
use micrograph::workspace::lockfile_form_breaks;
use micrograph::writer::{
    Built, Statements, WorkspaceInput, Writer, compose_documents, read_document,
};
use micrograph::{Drawn, Fail, Memory, Work, i_json_string};

use crate::copied::Copied;
use crate::pool::{Queued, engine_thread};
use crate::{Options, draw, drawing, failed, invalid, locked, thrown};

/// The engine's fact builder: producers write into it at once, each
/// workspace encoded on the engine's threads.
#[napi]
pub struct NativeFactWriter {
    writer: Mutex<Option<Arc<Writer>>>,
    predicates: Vec<u32>,
}

fn writer_of(held: &Mutex<Option<Arc<Writer>>>) -> napi::Result<Arc<Writer>> {
    locked(held)
        .clone()
        .ok_or_else(|| invalid("The builder has finished".into()))
}

fn bytes_of(flags: Copied<u32>) -> napi::Result<Vec<u8>> {
    flags
        .iter()
        .map(|&flag| u8::try_from(flag).map_err(|_| invalid(format!("No flags {flag}"))))
        .collect()
}

#[napi]
impl NativeFactWriter {
    /// Takes `[name, declaration]` pairs as JSON.
    #[napi(constructor, catch_unwind)]
    pub fn new(declarations: String) -> napi::Result<Self> {
        let (writer, predicates) =
            Writer::new(&declarations, Memory::engine().clone()).map_err(drawing)?;
        Ok(NativeFactWriter {
            writer: Mutex::new(Some(Arc::new(writer))),
            predicates,
        })
    }

    /// Each declared predicate's id, in declaration order.
    #[napi]
    pub fn predicates(&self) -> Vec<u32> {
        self.predicates.clone()
    }

    #[napi(catch_unwind)]
    pub fn producer(
        &self,
        tool: Vec<Utf16String>,
        source: Vec<Utf16String>,
        run: Vec<Utf16String>,
    ) -> napi::Result<u32> {
        writer_of(&self.writer)?
            .producer(&texts(tool)?, &texts(source)?, &texts(run)?)
            .map_err(thrown)
    }

    /// Statements of a producer and its packages.
    #[napi(ts_return_type = "Promise<void>")]
    pub fn state(
        &self,
        producer: u32,
        words: Vec<Utf16String>,
        rows: Copied<u32>,
        terms: Copied<u32>,
        texts: Copied<u8>,
        ends: Copied<u32>,
    ) -> napi::Result<Queued<StateTask>> {
        Ok(Queued::new(StateTask {
            writer: writer_of(&self.writer)?,
            producer,
            words,
            statements: Statements {
                rows: rows.into_vec(),
                terms: terms.into_vec(),
                texts: texts.into_vec(),
                ends: ends.into_vec(),
            },
        }))
    }

    /// Encodes the workspace and writes its facts; gives each statement whose
    /// subject names no term, the others all written.
    #[napi(ts_return_type = "Promise<string[]>")]
    #[allow(clippy::too_many_arguments)]
    pub fn commit(
        &self,
        producer: u32,
        words: Vec<Utf16String>,
        entries: Copied<i32>,
        entry_flags: Copied<u32>,
        depends_on: Copied<u32>,
        members: Copied<u32>,
        roots: Copied<u32>,
        member_packages: Copied<u32>,
        groups: Copied<u32>,
        group_flags: Copied<u32>,
        direct: Copied<u32>,
        rows: Copied<u32>,
        terms: Copied<u32>,
        texts: Copied<u8>,
        ends: Copied<u32>,
    ) -> napi::Result<Queued<CommitTask>> {
        Ok(Queued::new(CommitTask {
            writer: writer_of(&self.writer)?,
            producer,
            words,
            input: WorkspaceInput {
                words: Vec::new(),
                entries: entries.into_vec(),
                entry_flags: bytes_of(entry_flags)?,
                depends_on: depends_on.into_vec(),
                members: members.into_vec(),
                roots: roots.into_vec(),
                member_packages: member_packages.into_vec(),
                groups: groups.into_vec(),
                group_flags: bytes_of(group_flags)?,
                direct: direct.into_vec(),
                statements: Statements {
                    rows: rows.into_vec(),
                    terms: terms.into_vec(),
                    texts: texts.into_vec(),
                    ends: ends.into_vec(),
                },
            },
        }))
    }

    /// Ends the builder once its commits and statements have settled.
    #[napi(ts_return_type = "Promise<NativeFactDocument>")]
    pub fn finish(&self) -> napi::Result<Queued<FinishTask>> {
        let mut held = locked(&self.writer);
        let Some(writer) = held.take() else {
            return Err(invalid("The builder has finished".into()));
        };
        match Arc::try_unwrap(writer) {
            Ok(writer) => Ok(Queued::new(FinishTask {
                writer: Some(writer),
            })),
            Err(writer) => {
                *held = Some(writer);
                Err(invalid("A commit or statement has not settled".into()))
            }
        }
    }
}

fn words_bytes(words: &[Utf16String]) -> usize {
    words.iter().map(|units| units.len() * 2).sum()
}

fn statements_bytes(statements: &Statements) -> usize {
    (statements.rows.len() + statements.terms.len() + statements.ends.len()) * 4
        + statements.texts.len()
}

fn texts(units: Vec<Utf16String>) -> napi::Result<Vec<String>> {
    units
        .into_iter()
        .map(|units| i_json_string(&units).map_err(thrown))
        .collect()
}

pub struct StateTask {
    writer: Arc<Writer>,
    producer: u32,
    words: Vec<Utf16String>,
    statements: Statements,
}

impl Task for StateTask {
    type Output = ();
    type JsValue = ();

    fn compute(&mut self) -> napi::Result<()> {
        let _input = draw(words_bytes(&self.words) + statements_bytes(&self.statements))?;
        let words = texts(std::mem::take(&mut self.words))?;
        self.writer
            .state(self.producer, &words, &self.statements)
            .map_err(drawing)
    }

    fn resolve(&mut self, _: Env, _: ()) -> napi::Result<()> {
        Ok(())
    }
}

pub struct CommitTask {
    writer: Arc<Writer>,
    producer: u32,
    words: Vec<Utf16String>,
    input: WorkspaceInput,
}

impl Task for CommitTask {
    type Output = Vec<String>;
    type JsValue = Vec<String>;

    fn compute(&mut self) -> napi::Result<Vec<String>> {
        let input = &self.input;
        let numbers = input.entries.len()
            + input.depends_on.len()
            + input.members.len()
            + input.roots.len()
            + input.member_packages.len()
            + input.groups.len()
            + input.direct.len();
        let _input = draw(
            words_bytes(&self.words)
                + numbers * 4
                + input.entry_flags.len()
                + input.group_flags.len()
                + statements_bytes(&input.statements),
        )?;
        self.input.words = texts(std::mem::take(&mut self.words))?;
        let input = std::mem::take(&mut self.input);
        self.writer.commit(self.producer, input).map_err(drawing)
    }

    fn resolve(&mut self, _: Env, unnamed: Vec<String>) -> napi::Result<Vec<String>> {
        Ok(unnamed)
    }
}

pub struct FinishTask {
    writer: Option<Writer>,
}

impl Task for FinishTask {
    type Output = Built;
    type JsValue = NativeFactDocument;

    fn compute(&mut self) -> napi::Result<Built> {
        let writer = self
            .writer
            .take()
            .ok_or_else(|| invalid("The builder has finished".into()))?;
        writer.finish().map_err(drawing)
    }

    fn resolve(&mut self, _: Env, built: Built) -> napi::Result<NativeFactDocument> {
        Ok(built.into())
    }
}

/// A document of facts, held in the engine.
#[napi]
pub struct NativeFactDocument {
    built: Arc<Built>,
}

impl NativeFactDocument {
    pub fn document(&self) -> Arc<Document> {
        self.built.document.clone()
    }
}

impl From<Built> for NativeFactDocument {
    fn from(built: Built) -> NativeFactDocument {
        NativeFactDocument {
            built: Arc::new(built),
        }
    }
}

#[napi]
impl NativeFactDocument {
    /// The micrograph, in pieces of at most `size` bytes.
    #[napi]
    pub fn text(&self, size: u32) -> napi::Result<NativeFactText> {
        if !(1..=MOST_PIECE).contains(&size) {
            return Err(invalid(format!(
                "A piece holds 1 to {MOST_PIECE} bytes, not {size}"
            )));
        }
        let (pieces, received) = sync_channel(2);
        let built = self.built.clone();
        let closed = Arc::new(AtomicBool::new(false));
        let mut out = Pieces {
            pieces,
            piece: Vec::new(),
            drawn: draw(0)?,
            size: size as usize,
            short: None,
            closed: closed.clone(),
        };
        out.open()
            .map_err(|_| drawing(out.short.take().expect("a refused draw")))?;
        engine_thread(move || {
            let written = panic::catch_unwind(AssertUnwindSafe(|| {
                let written = built.write(&mut out).and_then(|()| {
                    out.flush_piece()
                        .map_err(|problem| Fail::Error(problem.to_string()))
                });
                written.map_err(|fail| drawing(out.short.take().unwrap_or(fail)))
            }))
            .unwrap_or_else(|cause| Err(failed("write", cause)));
            if let Err(problem) = written {
                let _ = out.pieces.send(Err(problem));
            }
        })?;
        Ok(NativeFactText {
            pieces: Arc::new(Mutex::new(Some(received))),
            pending: Arc::new(AtomicBool::new(false)),
            closed,
        })
    }

    #[napi]
    pub fn graphs(&self) -> u32 {
        self.built.document.graphs().len() as u32
    }

    #[napi]
    pub fn workspaces(&self) -> Vec<u32> {
        self.built
            .document
            .graphs()
            .map(|graph| graph.workspaces())
            .collect()
    }

    #[napi]
    pub fn words(&self) -> u32 {
        self.built.document.words().len() as u32
    }

    #[napi]
    pub fn word(&self, word: u32) -> napi::Result<String> {
        let words = self.built.document.words();
        if word as usize >= words.len() {
            return Err(invalid(format!(
                "No word {word} of the document's {}",
                words.len()
            )));
        }
        Ok(words.get(word).to_string())
    }

    #[napi]
    pub fn word_of(&self, text: Utf16String) -> Option<u32> {
        let text = i_json_string(&text).ok()?;
        self.built.document.words().find(&text)
    }

    /// The host's declarations, `[name, entry]` pairs as JSON.
    #[napi]
    pub fn declarations(&self) -> napi::Result<String> {
        self.built.declarations().map_err(thrown)
    }
}

/// A workspace not in lockfile form (W13).
#[napi(object)]
pub struct NativeFormBreak {
    pub graph: u32,
    pub workspace: u32,
    pub detail: String,
}

/// W13 of every workspace of `document`, within `options`' budgets.
#[napi(ts_return_type = "Promise<NativeFormBreak[]>")]
pub fn fact_form_breaks(
    document: &NativeFactDocument,
    options: String,
) -> napi::Result<Queued<FormBreaksTask>> {
    let options: Options =
        serde_json::from_str(&options).map_err(|problem| invalid(problem.to_string()))?;
    Ok(Queued::new(FormBreaksTask {
        document: document.document(),
        options,
        asked: Instant::now(),
    }))
}

pub struct FormBreaksTask {
    document: Arc<Document>,
    options: Options,
    asked: Instant,
}

impl Task for FormBreaksTask {
    type Output = Vec<NativeFormBreak>;
    type JsValue = Vec<NativeFormBreak>;

    fn compute(&mut self) -> napi::Result<Vec<NativeFormBreak>> {
        let meter = self.options.meter(self.asked);
        meter.checked().map_err(thrown)?;
        let breaks = lockfile_form_breaks(&self.document, &mut Work::new("check", &meter))
            .map_err(thrown)?;
        Ok(breaks
            .into_iter()
            .map(|found| NativeFormBreak {
                graph: found.graph,
                workspace: found.workspace,
                detail: found.detail,
            })
            .collect())
    }

    fn resolve(
        &mut self,
        _: Env,
        breaks: Vec<NativeFormBreak>,
    ) -> napi::Result<Vec<NativeFormBreak>> {
        Ok(breaks)
    }
}

const MOST_PIECE: u32 = 1 << 30;

// A large size grows its piece as written instead of reserving it whole.
fn piece_room(size: usize) -> usize {
    size.min(1 << 20)
}

/// A piece, drawn from the engine until the host holds it.
type Piece = napi::Result<(Vec<u8>, Drawn)>;

struct Pieces {
    pieces: SyncSender<Piece>,
    piece: Vec<u8>,
    drawn: Drawn,
    size: usize,
    short: Option<Fail>,
    closed: Arc<AtomicBool>,
}

impl Pieces {
    fn refused(&mut self, short: Fail) -> io::Error {
        self.short = Some(short);
        io::Error::other("the engine is short of memory")
    }

    fn open(&mut self) -> io::Result<()> {
        self.room(piece_room(self.size))
    }

    /// Draws room for `bytes` in the piece before it is allocated.
    fn room(&mut self, bytes: usize) -> io::Result<()> {
        if bytes <= self.piece.capacity() {
            return Ok(());
        }
        let room = bytes.max(2 * self.piece.capacity()).min(self.size);
        self.drawn
            .resize(TEXT, room)
            .map_err(|short| self.refused(short))?;
        self.piece.reserve_exact(room - self.piece.len());
        self.drawn.settle(self.piece.capacity());
        Ok(())
    }

    fn flush_piece(&mut self) -> io::Result<()> {
        if self.piece.is_empty() {
            return Ok(());
        }
        if self.closed.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "the text was closed",
            ));
        }
        let piece = std::mem::take(&mut self.piece);
        let mut drawn = self.drawn.memory().none();
        std::mem::swap(&mut drawn, &mut self.drawn);
        drawn.settle(piece.capacity());
        self.pieces
            .send(Ok((piece, drawn)))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "the text was dropped"))
    }
}

const TEXT: &str = "A fact text";

impl io::Write for Pieces {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.closed.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "the text was closed",
            ));
        }
        let mut rest = bytes;
        while !rest.is_empty() {
            // Opened only for more bytes, so the last piece draws nothing past the text.
            if self.piece.capacity() == 0 {
                self.open()?;
            }
            let taken = rest.len().min(self.size - self.piece.len());
            self.room(self.piece.len() + taken)?;
            self.piece.extend_from_slice(&rest[..taken]);
            rest = &rest[taken..];
            if self.piece.len() >= self.size {
                self.flush_piece()?;
            }
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A document's text in pieces; the writer waits while two are unread. One
/// piece is asked for at a time, so pieces come in order.
#[napi]
pub struct NativeFactText {
    pieces: Received,
    pending: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
}

type Received = Arc<Mutex<Option<Receiver<Piece>>>>;

#[napi]
impl NativeFactText {
    #[napi(ts_return_type = "Promise<Buffer | null>")]
    pub fn next(&self) -> napi::Result<Queued<PieceTask>> {
        if self.pending.swap(true, Ordering::AcqRel) {
            return Err(invalid("A piece is pending".into()));
        }
        Ok(Queued::alone(PieceTask {
            pieces: self.pieces.clone(),
            pending: self.pending.clone(),
            closed: self.closed.clone(),
        }))
    }

    /// Stops the writer; later pieces are none. Never waits for a pending piece.
    #[napi]
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        match self.pieces.try_lock() {
            Ok(mut pieces) => drop(pieces.take()),
            Err(TryLockError::Poisoned(poisoned)) => drop(poisoned.into_inner().take()),
            Err(TryLockError::WouldBlock) => {}
        }
    }
}

pub struct PieceTask {
    pieces: Received,
    pending: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
}

#[expect(
    clippy::disallowed_types,
    reason = "handed to the host, never read from it"
)]
impl Task for PieceTask {
    type Output = Option<(Vec<u8>, Drawn)>;
    type JsValue = Option<Buffer>;

    fn compute(&mut self) -> napi::Result<Option<(Vec<u8>, Drawn)>> {
        let mut pieces = locked(&self.pieces);
        let piece = match pieces.as_ref().map(Receiver::recv) {
            Some(Ok(piece)) => piece.map(Some),
            Some(Err(_)) | None => Ok(None),
        };
        if self.closed.load(Ordering::Acquire) {
            pieces.take();
            return Ok(None);
        }
        piece
    }

    fn resolve(&mut self, _: Env, piece: Option<(Vec<u8>, Drawn)>) -> napi::Result<Option<Buffer>> {
        Ok(piece.map(|(piece, _drawn)| Buffer::from(piece)))
    }
}

// On drop, not in `finally`: a task that never queues frees the text too.
impl Drop for PieceTask {
    fn drop(&mut self) {
        self.pending.store(false, Ordering::Release);
    }
}

/// Reads a micrograph's bytes on the engine's threads.
#[napi(ts_return_type = "Promise<NativeFactDocument>")]
pub fn read_fact_document(bytes: Copied<u8>) -> Queued<ReadTask> {
    Queued::new(ReadTask {
        bytes: bytes.into_vec(),
    })
}

pub struct ReadTask {
    bytes: Vec<u8>,
}

impl Task for ReadTask {
    type Output = Built;
    type JsValue = NativeFactDocument;

    fn compute(&mut self) -> napi::Result<Built> {
        let bytes = std::mem::take(&mut self.bytes);
        let _input = draw(bytes.len())?;
        read_document(&bytes, Memory::engine().clone()).map_err(drawing)
    }

    fn resolve(&mut self, _: Env, built: Built) -> napi::Result<NativeFactDocument> {
        Ok(built.into())
    }
}

/// The union of `documents` (§6).
#[napi(ts_return_type = "Promise<NativeFactDocument>")]
pub fn compose_fact_documents(documents: Vec<&NativeFactDocument>) -> Queued<ComposeTask> {
    Queued::new(ComposeTask {
        documents: documents
            .into_iter()
            .map(|document| document.built.clone())
            .collect(),
    })
}

pub struct ComposeTask {
    documents: Vec<Arc<Built>>,
}

impl Task for ComposeTask {
    type Output = Built;
    type JsValue = NativeFactDocument;

    fn compute(&mut self) -> napi::Result<Built> {
        let documents: Vec<&Built> = self.documents.iter().map(Arc::as_ref).collect();
        compose_documents(&documents, Memory::engine().clone()).map_err(drawing)
    }

    fn resolve(&mut self, _: Env, built: Built) -> napi::Result<NativeFactDocument> {
        Ok(built.into())
    }
}
