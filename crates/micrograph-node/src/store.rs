use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Mutex, Weak};

use napi::bindgen_prelude::{
    AsyncTask, Buffer, Int32Array, ToNapiValue, TypeName, Uint32Array, Utf16String,
};
use napi::{Env, Task};
use napi_derive::napi;

use micrograph::{Done, Fail, Numbering, Reached, RecordWriter, Spec, Store, StoreMark};

use crate::{NativeSpec, failed, locked, thrown};

struct Held {
    store: Store,
    // A panic mid-write leaves the store neither as it was nor written.
    broken: bool,
}

type Shared = Arc<Mutex<Held>>;

fn unbroken(held: &Held) -> napi::Result<()> {
    if held.broken {
        return Err(thrown(Fail::Error(
            "The store failed in an earlier write".into(),
        )));
    }
    Ok(())
}

fn writing<T>(held: &Mutex<Held>, write: impl FnOnce(&mut Store) -> Done<T>) -> napi::Result<T> {
    let mut held = locked(held);
    unbroken(&held)?;
    match panic::catch_unwind(AssertUnwindSafe(|| write(&mut held.store))) {
        Ok(done) => done.map_err(thrown),
        Err(cause) => {
            held.broken = true;
            Err(failed("store", cause))
        }
    }
}

/// A store's nodes, as `Store` holds them, behind a lock the threadpool shares.
#[napi]
pub struct NativeStore {
    held: Shared,
    // Kept apart from the lock, which a task on the threadpool may hold.
    spec: Arc<Spec>,
}

/// A numbering: the nodes in position order, and each kind's block's count.
#[napi]
pub struct NativeNumbering {
    numbering: Arc<Numbering>,
    order: Vec<i32>,
    counts: Vec<u32>,
}

#[napi]
impl NativeNumbering {
    #[napi(getter)]
    pub fn order(&self) -> Int32Array {
        Int32Array::new(self.order.clone())
    }

    /// By kind index.
    #[napi(getter)]
    pub fn counts(&self) -> Uint32Array {
        Uint32Array::new(self.counts.clone())
    }
}

// On the threadpool, so the JS thread only takes the result.
fn numbered(store: &Store, numbering: Done<Arc<Numbering>>) -> Done<NativeNumbering> {
    let numbering = numbering?;
    let spec = store.spec();
    let counts = numbering
        .tables
        .iter()
        .map(|table| table.len() as u32)
        .collect();
    let order = numbering.order(spec).collect();
    Ok(NativeNumbering {
        numbering,
        order,
        counts,
    })
}

/// What a store held, to roll back to once.
#[napi]
pub struct NativeMark {
    mark: Mutex<Option<StoreMark>>,
    size: u32,
    strings: u32,
}

#[napi]
impl NativeMark {
    #[napi(getter)]
    pub fn size(&self) -> u32 {
        self.size
    }

    /// How many strings the store held, the empty one included.
    #[napi(getter)]
    pub fn strings(&self) -> u32 {
        self.strings
    }
}

/// Rows added since a size: kinds, forms, each row's kind's string columns as
/// string ids (0 for none), and each of its form's lists by length and targets.
#[napi(object, object_from_js = false)]
pub struct NativeRows {
    pub kinds: Int32Array,
    pub forms: Int32Array,
    pub strings: Int32Array,
    pub lists: Int32Array,
}

/// What a store's roots reach, to add to another store of its spec.
#[napi]
pub struct NativeReached {
    reached: Arc<Reached>,
}

#[napi]
impl NativeReached {
    /// Each row's node in the store it was read from.
    #[napi(getter)]
    pub fn nodes(&self) -> Int32Array {
        Int32Array::new(self.reached.nodes.clone())
    }
}

impl NativeStore {
    /// A write or read on the threadpool, under the store's lock.
    pub(crate) fn write_task<T: Settled>(
        &self,
        write: impl FnOnce(&mut Store) -> Done<T> + Send + 'static,
    ) -> AsyncTask<StoreTask<T>> {
        StoreTask::new(self, write)
    }

    pub(crate) fn spec(&self) -> &Arc<Spec> {
        &self.spec
    }

    pub(crate) fn token(&self) -> StoreToken {
        StoreToken(Arc::downgrade(&self.held))
    }

    pub(crate) fn is(&self, token: &StoreToken) -> bool {
        Weak::ptr_eq(&token.0, &Arc::downgrade(&self.held))
    }
}

/// Which store a value belongs to, without keeping the store alive.
pub(crate) struct StoreToken(Weak<Mutex<Held>>);

#[napi]
impl NativeStore {
    #[napi(constructor)]
    pub fn new(spec: &NativeSpec) -> Self {
        NativeStore {
            held: Arc::new(Mutex::new(Held {
                store: Store::new(spec.spec.clone()),
                broken: false,
            })),
            spec: spec.spec.clone(),
        }
    }

    #[napi(getter)]
    pub fn size(&self) -> u32 {
        locked(&self.held).store.size() as u32
    }

    /// One row as `commit` takes it, naming only stored nodes.
    #[napi(catch_unwind)]
    pub fn add(&self, row: Int32Array, text: Utf16String) -> napi::Result<i32> {
        writing(&self.held, |store| store.add(&row, &text))
    }

    /// Rows that name stored nodes or each other, `~at` for row `at`. Each row
    /// is its kind and form, each of its kind's strings by its length in
    /// `text` or -1 for none, then each of its form's lists by length and
    /// targets. Gives each row's node; a refused batch leaves the store as it was.
    #[napi(ts_return_type = "Promise<Int32Array>")]
    pub fn commit(&self, rows: Int32Array, text: Utf16String) -> AsyncTask<StoreTask<Vec<i32>>> {
        let rows = rows.to_vec();
        StoreTask::new(self, move |store| store.commit(&rows, &text))
    }

    #[napi]
    pub fn mark(&self) -> NativeMark {
        let mark = locked(&self.held).store.mark();
        NativeMark {
            size: mark.size() as u32,
            strings: mark.strings() as u32,
            mark: Mutex::new(Some(mark)),
        }
    }

    #[napi(catch_unwind)]
    pub fn roll_back(&self, mark: &NativeMark) -> napi::Result<()> {
        let Some(mark) = locked(&mark.mark).take() else {
            return Err(thrown(Fail::Error("The mark is rolled back to".into())));
        };
        writing(&self.held, |store| {
            if mark.size() > store.size() || mark.strings() > store.string_count() {
                return Err(Fail::Error("The mark is past what the store holds".into()));
            }
            store.roll_back(mark);
            Ok(())
        })
    }

    /// Into an empty store, a document's JSON text, numbered as it is.
    #[napi(ts_return_type = "Promise<NativeNumbering>")]
    pub fn load(&self, document: Buffer) -> AsyncTask<StoreTask<NativeNumbering>> {
        // The host may change its buffer while the task reads it.
        let document = document.to_vec();
        StoreTask::new(self, move |store| {
            let numbering = store.load(&document);
            numbered(store, numbering)
        })
    }

    /// A document's JSON text, merged with what the store holds.
    #[napi(ts_return_type = "Promise<void>")]
    pub fn add_document(&self, document: Buffer) -> AsyncTask<StoreTask<()>> {
        let document = document.to_vec();
        StoreTask::new(self, move |store| store.add_document(&document))
    }

    /// What the roots among the first `size` nodes reach.
    #[napi(ts_return_type = "Promise<NativeReached>")]
    pub fn reached(&self, size: u32) -> AsyncTask<StoreTask<Arc<Reached>>> {
        StoreTask::new(self, move |store| {
            store.reached(size as usize).map(Arc::new)
        })
    }

    /// Gives each reached row's node here.
    #[napi(ts_return_type = "Promise<Int32Array>")]
    pub fn add_store(&self, reached: &NativeReached) -> AsyncTask<StoreTask<Vec<i32>>> {
        let reached = reached.reached.clone();
        StoreTask::new(self, move |store| store.add_store(&reached))
    }

    /// The numbering of the first `size` nodes, which no later node changes.
    #[napi(ts_return_type = "Promise<NativeNumbering>")]
    pub fn numbering(&self, size: u32) -> AsyncTask<StoreTask<NativeNumbering>> {
        StoreTask::new(self, move |store| {
            let numbering = store.numbering(size as usize);
            numbered(store, numbering)
        })
    }

    /// The numbering of the document loaded, until the store changes; else its own.
    #[napi(ts_return_type = "Promise<NativeNumbering>")]
    pub fn document_numbering(&self, size: u32) -> AsyncTask<StoreTask<NativeNumbering>> {
        StoreTask::new(self, move |store| {
            let numbering = store.document_numbering(size as usize);
            numbered(store, numbering)
        })
    }

    /// The node records a numbering writes, block by block.
    #[napi]
    pub fn records(&self, numbering: &NativeNumbering) -> NativeRecords {
        NativeRecords {
            held: self.held.clone(),
            numbering: numbering.numbering.clone(),
            writer: Arc::new(RecordWriter::new(&self.spec)),
            next: Arc::new(Mutex::new((0, 0))),
        }
    }

    #[napi(catch_unwind)]
    pub fn rows(&self, from: u32) -> napi::Result<NativeRows> {
        let held = locked(&self.held);
        unbroken(&held)?;
        let store = &held.store;
        let records = store.records();
        let spec = store.spec();
        let (mut kinds, mut forms, mut strings, mut lists) = (vec![], vec![], vec![], vec![]);
        for node in from as i32..store.size() as i32 {
            let kind = records.kind_of(node);
            let form = records
                .form_of(node)
                .ok_or_else(|| thrown(Fail::Error(format!("No node {node}"))))?;
            kinds.push(kind);
            forms.push(form as i32);
            strings.extend(
                records
                    .strings_of(node)
                    .iter()
                    .map(|string| string.map_or(0, |symbol| symbol.first_seen() as i32)),
            );
            for slot in 0..spec.slots(kind as usize, form).len() {
                let targets = records.list(node, slot);
                lists.push(targets.len() as i32);
                lists.extend_from_slice(targets);
            }
        }
        Ok(NativeRows {
            kinds: Int32Array::new(kinds),
            forms: Int32Array::new(forms),
            strings: Int32Array::new(strings),
            lists: Int32Array::new(lists),
        })
    }

    /// The texts of the string ids from `from` on; ids start at 1, the empty string's.
    #[napi(catch_unwind)]
    pub fn texts(&self, from: u32) -> napi::Result<Vec<String>> {
        let held = locked(&self.held);
        unbroken(&held)?;
        Ok(held
            .store
            .texts(from as usize)
            .map(str::to_string)
            .collect())
    }
}

/// A numbering's node records, written a batch at a time.
#[napi]
pub struct NativeRecords {
    held: Shared,
    numbering: Arc<Numbering>,
    writer: Arc<RecordWriter>,
    // The block, by its place in the spec's order, and the record in it.
    next: Arc<Mutex<(usize, usize)>>,
}

/// Records of one block, each on its own line; none past the last block.
#[napi(object, object_from_js = false)]
pub struct NativeRecordBatch {
    pub block: Option<String>,
    pub text: String,
}

#[napi]
impl NativeRecords {
    /// The next records of one block, about `max_bytes` of them, at least one.
    #[napi(ts_return_type = "Promise<NativeRecordBatch>")]
    pub fn next(&self, max_bytes: u32) -> AsyncTask<RecordsTask> {
        AsyncTask::new(RecordsTask {
            held: self.held.clone(),
            numbering: self.numbering.clone(),
            writer: self.writer.clone(),
            next: self.next.clone(),
            max_bytes: max_bytes as usize,
        })
    }
}

pub struct RecordsTask {
    held: Shared,
    numbering: Arc<Numbering>,
    writer: Arc<RecordWriter>,
    next: Arc<Mutex<(usize, usize)>>,
    max_bytes: usize,
}

impl Task for RecordsTask {
    type Output = NativeRecordBatch;
    type JsValue = NativeRecordBatch;

    fn compute(&mut self) -> napi::Result<NativeRecordBatch> {
        let held = locked(&self.held);
        unbroken(&held)?;
        let mut next = locked(&self.next);
        let store = &held.store;
        let spec = store.spec();
        let written = panic::catch_unwind(AssertUnwindSafe(|| {
            let (mut block, mut at) = *next;
            while block < spec.blocks.len()
                && at >= self.numbering.tables[spec.blocks[block] as usize].len()
            {
                block += 1;
                at = 0;
            }
            let Some(&kind) = spec.blocks.get(block) else {
                *next = (block, at);
                return NativeRecordBatch {
                    block: None,
                    text: String::new(),
                };
            };
            let table = &self.numbering.tables[kind as usize];
            let mut text = String::new();
            while at < table.len() && (text.is_empty() || text.len() < self.max_bytes) {
                if !text.is_empty() {
                    text.push('\n');
                }
                self.writer
                    .write(store, &self.numbering, table[at], &mut text);
                at += 1;
            }
            *next = (block, at);
            NativeRecordBatch {
                block: Some(spec.kinds[kind as usize].block_key.clone()),
                text,
            }
        }));
        written.map_err(|cause| failed("writer", cause))
    }

    fn resolve(&mut self, _: Env, batch: NativeRecordBatch) -> napi::Result<NativeRecordBatch> {
        Ok(batch)
    }
}

/// What a store's task gives, as the wrapper takes it.
pub trait Settled: Send + Sized + 'static {
    type Js: ToNapiValue + TypeName;
    fn settled(self) -> Self::Js;
}

impl Settled for () {
    type Js = ();
    fn settled(self) {}
}

impl Settled for Vec<i32> {
    type Js = Int32Array;
    fn settled(self) -> Int32Array {
        Int32Array::new(self)
    }
}

impl Settled for NativeNumbering {
    type Js = NativeNumbering;
    fn settled(self) -> NativeNumbering {
        self
    }
}

impl Settled for Arc<Reached> {
    type Js = NativeReached;
    fn settled(self) -> NativeReached {
        NativeReached { reached: self }
    }
}

type Write<T> = Box<dyn FnOnce(&mut Store) -> Done<T> + Send>;

/// A store's write or read, on the threadpool.
pub struct StoreTask<T: Settled> {
    held: Shared,
    write: Option<Write<T>>,
}

impl<T: Settled> StoreTask<T> {
    fn new(
        store: &NativeStore,
        write: impl FnOnce(&mut Store) -> Done<T> + Send + 'static,
    ) -> AsyncTask<StoreTask<T>> {
        AsyncTask::new(StoreTask {
            held: store.held.clone(),
            write: Some(Box::new(write)),
        })
    }
}

impl<T: Settled> Task for StoreTask<T> {
    type Output = T;
    type JsValue = T::Js;

    fn compute(&mut self) -> napi::Result<T> {
        let write = self
            .write
            .take()
            .ok_or_else(|| thrown(Fail::Error("The store's task ran twice".into())))?;
        writing(&self.held, write)
    }

    fn resolve(&mut self, _: Env, output: T) -> napi::Result<T::Js> {
        Ok(output.settled())
    }
}
