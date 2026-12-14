use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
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
use micrograph::{Fail, Work, i_json_string};

use crate::copied::Copied;
use crate::pool::{Queued, engine_thread};
use crate::{Options, failed, invalid, locked, thrown};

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
        let declarations: serde_json::Value = serde_json::from_str(&declarations)
            .map_err(|problem| invalid(format!("Declarations are no JSON: {problem}")))?;
        let (writer, predicates) = Writer::new(&declarations).map_err(thrown)?;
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
                words: Vec::new(),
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
                    words: Vec::new(),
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
        self.statements.words = texts(std::mem::take(&mut self.words))?;
        self.writer
            .state(self.producer, &self.statements)
            .map_err(thrown)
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
        self.input.words = texts(std::mem::take(&mut self.words))?;
        let input = std::mem::take(&mut self.input);
        self.writer.commit(self.producer, input).map_err(thrown)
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
        writer.finish().map_err(thrown)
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
        engine_thread(move || {
            let mut out = Pieces {
                pieces,
                piece: Vec::with_capacity(piece_room(size)),
                size: size as usize,
            };
            let written = panic::catch_unwind(AssertUnwindSafe(|| {
                built.write(&mut out).map_err(thrown)?;
                out.flush_piece()
                    .map_err(|problem| thrown(Fail::Error(problem.to_string())))
            }))
            .unwrap_or_else(|cause| Err(failed("write", cause)));
            if let Err(problem) = written {
                let _ = out.pieces.send(Err(problem));
            }
        })?;
        Ok(NativeFactText {
            pieces: Arc::new(Mutex::new(Some(received))),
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
fn piece_room(size: u32) -> usize {
    size.min(1 << 20) as usize
}

type Piece = napi::Result<Vec<u8>>;

struct Pieces {
    pieces: SyncSender<Piece>,
    piece: Vec<u8>,
    size: usize,
}

impl Pieces {
    fn flush_piece(&mut self) -> io::Result<()> {
        if self.piece.is_empty() {
            return Ok(());
        }
        let piece = std::mem::replace(
            &mut self.piece,
            Vec::with_capacity(piece_room(self.size as u32)),
        );
        self.pieces
            .send(Ok(piece))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "the text was dropped"))
    }
}

impl io::Write for Pieces {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut rest = bytes;
        while !rest.is_empty() {
            let taken = rest.len().min(self.size - self.piece.len());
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

/// A document's text in pieces; the writer waits while two are unread.
#[napi]
pub struct NativeFactText {
    pieces: Received,
}

type Received = Arc<Mutex<Option<Receiver<Piece>>>>;

#[napi]
impl NativeFactText {
    #[napi(ts_return_type = "Promise<Buffer | null>")]
    pub fn next(&self) -> Queued<PieceTask> {
        Queued::alone(PieceTask {
            pieces: self.pieces.clone(),
        })
    }

    /// Stops the writer; later pieces are none.
    #[napi]
    pub fn close(&self) {
        locked(&self.pieces).take();
    }
}

pub struct PieceTask {
    pieces: Received,
}

#[expect(
    clippy::disallowed_types,
    reason = "handed to the host, never read from it"
)]
impl Task for PieceTask {
    type Output = Option<Vec<u8>>;
    type JsValue = Option<Buffer>;

    fn compute(&mut self) -> napi::Result<Option<Vec<u8>>> {
        let pieces = locked(&self.pieces);
        match pieces.as_ref().map(Receiver::recv) {
            Some(Ok(piece)) => piece.map(Some),
            Some(Err(_)) | None => Ok(None),
        }
    }

    fn resolve(&mut self, _: Env, piece: Option<Vec<u8>>) -> napi::Result<Option<Buffer>> {
        Ok(piece.map(Buffer::from))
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
        read_document(&bytes).map_err(thrown)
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
        compose_documents(&documents).map_err(thrown)
    }

    fn resolve(&mut self, _: Env, built: Built) -> napi::Result<NativeFactDocument> {
        Ok(built.into())
    }
}
