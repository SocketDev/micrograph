use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use napi::bindgen_prelude::{Int32Array, Int32ArraySlice};
use napi::{Env, Task};
use napi_derive::napi;

use micrograph::{Beneath, Fail, Held, Pieces, Refusal, ValueCopies};

use crate::loaded::{
    self, NativeLoaded, NativeOverlayValues, NativeUnder, listed, listed_all, nodes_at,
};
use crate::overlay::{NativeRegistry, registries};
use crate::pool::Queued;
use crate::store::{NativeNumbering, NativeStore, Shared, StoreTask, unbroken};
use crate::{closed, failed, invalid, locked, overlay_refused, thrown};

pub(crate) struct Bound {
    pub(crate) held: Held,
    // A panic mid-write leaves the values neither as they were nor written.
    broken: bool,
    closed: bool,
    // Bumped by every change kept, so a text written over several reads refuses values changed meanwhile.
    pub(crate) revision: u64,
    // A refused change in an open batch keeps what it did until the batch rolls back.
    batching: bool,
}

impl Bound {
    fn changed<T, E>(&mut self, change: &Result<T, E>) {
        if change.is_ok() || self.batching {
            self.revision += 1;
        }
    }
}

/// Overlay values set on the subjects of one store's nodes.
#[napi]
pub struct NativeHeld {
    pub(crate) store: Shared,
    pub(crate) bound: Arc<Mutex<Bound>>,
}

pub(crate) fn unbroken_values(bound: &Bound) -> napi::Result<()> {
    if bound.closed {
        return Err(closed("overlay values"));
    }
    if bound.broken {
        return Err(thrown(Fail::Error(
            "The overlay values failed in an earlier write".into(),
        )));
    }
    Ok(())
}

// A change to the values under the store's lock; a panic in it breaks them.
fn changing<T>(
    held: &NativeHeld,
    change: impl FnOnce(&mut Held, &micrograph::Store) -> Result<T, Refusal>,
) -> napi::Result<T> {
    let store = locked(&held.store);
    unbroken(&store)?;
    change_bound(held, &store.store, change)
}

// Like `changing`, the store already locked: a store's lock is always taken before any values'.
fn change_bound<T>(
    held: &NativeHeld,
    store: &micrograph::Store,
    change: impl FnOnce(&mut Held, &micrograph::Store) -> Result<T, Refusal>,
) -> napi::Result<T> {
    let mut bound = locked(&held.bound);
    unbroken_values(&bound)?;
    let bound = &mut *bound;
    match panic::catch_unwind(AssertUnwindSafe(|| change(&mut bound.held, store))) {
        Ok(changed) => {
            bound.changed(&changed);
            changed.map_err(overlay_refused)
        }
        Err(cause) => {
            bound.broken = true;
            Err(failed("overlay values", cause))
        }
    }
}

fn reading<T>(held: &NativeHeld, read: impl FnOnce(&mut Held) -> T) -> napi::Result<T> {
    read_values(&held.bound, read)
}

// A read of the values, whose panic leaves them as they were.
fn read_values<T>(bound: &Mutex<Bound>, read: impl FnOnce(&mut Held) -> T) -> napi::Result<T> {
    let mut bound = locked(bound);
    unbroken_values(&bound)?;
    panic::catch_unwind(AssertUnwindSafe(|| read(&mut bound.held)))
        .map_err(|cause| failed("overlay values", cause))
}

// Locks `from`'s store and `into`'s, one lock where they share one: two
// stores in address order, so copies either way cannot wait on each other.
fn two_stores<'a>(
    into: &'a Shared,
    from: &'a Shared,
) -> (
    std::sync::MutexGuard<'a, crate::store::Held>,
    Option<std::sync::MutexGuard<'a, crate::store::Held>>,
) {
    if Arc::ptr_eq(into, from) {
        (locked(into), None)
    } else if Arc::as_ptr(into) < Arc::as_ptr(from) {
        let store = locked(into);
        (store, Some(locked(from)))
    } else {
        let other = locked(from);
        (locked(into), Some(other))
    }
}

// A change to the values that reads loaded overlays, both already locked;
// a panic in it breaks both.
fn changing_loaded<T>(
    bound: &mut Bound,
    loaded: &NativeLoaded,
    read: &mut Option<loaded::Bound>,
    change: impl FnOnce(&mut Held, &mut loaded::Bound) -> Result<T, Refusal>,
) -> napi::Result<T> {
    let changed = on_loaded(bound, loaded, read, change);
    bound.changed(&changed);
    changed
}

// Runs `run` on the values and the overlays, a panic breaking both.
fn on_loaded<T>(
    bound: &mut Bound,
    loaded: &NativeLoaded,
    read: &mut Option<loaded::Bound>,
    run: impl FnOnce(&mut Held, &mut loaded::Bound) -> Result<T, Refusal>,
) -> napi::Result<T> {
    unbroken_values(bound)?;
    let mut held_broken = false;
    let ran = loaded.read_bound(read, |read| {
        match panic::catch_unwind(AssertUnwindSafe(|| run(&mut bound.held, read))) {
            Ok(ran) => ran,
            Err(cause) => {
                held_broken = true;
                panic::resume_unwind(cause)
            }
        }
    });
    bound.broken |= held_broken;
    ran
}

// Like `changing`, reading overlays loaded for the same store: the store's
// lock, then the values', then the overlays'.
fn with_loaded<T>(
    held: &NativeHeld,
    loaded: &NativeLoaded,
    change: impl FnOnce(&mut Held, &micrograph::Store, &mut loaded::Bound) -> Result<T, Refusal>,
) -> napi::Result<T> {
    if !Arc::ptr_eq(&held.store, &loaded.store) {
        return Err(invalid("The overlays were read for another store".into()));
    }
    let store = locked(&held.store);
    unbroken(&store)?;
    loaded.intact_in(&store, None)?;
    let mut bound = locked(&held.bound);
    let mut read = locked(&loaded.bound);
    changing_loaded(&mut bound, loaded, &mut read, |held, read| {
        change(held, &store.store, read)
    })
}

/// The values of a `NativeHeld`, for a walk of loaded overlays to read.
pub(crate) struct HeldValues(Arc<Mutex<Bound>>);

impl HeldValues {
    pub(crate) fn reading<T>(&self, read: impl FnOnce(&Held) -> T) -> napi::Result<T> {
        read_values(&self.0, |held| read(held))
    }
}

/// An overlay's values, each with its subject's positions in a numbering.
#[napi(object, object_from_js = false)]
#[expect(
    clippy::disallowed_types,
    reason = "handed to the host, never read from it"
)]
pub struct NativeHeldTexts {
    pub positions: Int32Array,
    pub texts: Vec<String>,
}

impl NativeHeld {
    /// Its values, for a walk of overlays read for `store`.
    pub(crate) fn values_of(&self, store: &Shared) -> napi::Result<HeldValues> {
        if !Arc::ptr_eq(&self.store, store) {
            return Err(invalid("The values are set on another store".into()));
        }
        Ok(HeldValues(self.bound.clone()))
    }
}

#[napi]
impl NativeHeld {
    #[napi(constructor, catch_unwind)]
    pub fn new(
        store: &NativeStore,
        registry: &NativeRegistry,
        built_ins: &NativeRegistry,
    ) -> napi::Result<Self> {
        let (registry, built_ins) = registries(store.spec(), registry, built_ins)?;
        let held =
            Held::new(&registry, built_ins).map_err(|problem| thrown(Fail::Error(problem)))?;
        Ok(NativeHeld {
            store: store.shared(),
            bound: Arc::new(Mutex::new(Bound {
                held,
                broken: false,
                closed: false,
                revision: 0,
                batching: false,
            })),
        })
    }

    /// Drops every value it holds, once a write or read in flight ends; every
    /// later write or read refuses.
    #[napi]
    pub fn close(&self) {
        let mut bound = locked(&self.bound);
        bound.closed = true;
        bound.held.release();
    }

    /// The overlay a registry's name or a key `own` gave names.
    #[napi(catch_unwind)]
    pub fn overlay(&self, key: String) -> napi::Result<Option<u32>> {
        reading(self, |held| held.overlay(&key).map(|at| at as u32))
    }

    /// Gives `key` to the overlay declared at `at` in `declarations`, a
    /// declaration block's JSON text by members' names, or with none to the
    /// built-in overlay `name`.
    #[napi(catch_unwind)]
    pub fn own(
        &self,
        key: String,
        name: String,
        declarations: Option<String>,
        at: Option<u32>,
    ) -> napi::Result<u32> {
        let declared = match (&declarations, at) {
            (Some(records), Some(at)) => Some((records.as_str(), at as usize)),
            (None, None) => None,
            _ => {
                return Err(invalid(
                    "Declarations come with the index of the one owned".into(),
                ));
            }
        };
        changing(self, |held, store| {
            Ok(held.own(&key, &name, declared, store)? as u32)
        })
    }

    /// A value, as JSON text, of `overlay` for the subject `path` names.
    #[napi(catch_unwind)]
    pub fn set(&self, overlay: u32, path: Int32ArraySlice<'_>, value: String) -> napi::Result<()> {
        changing(self, |held, store| {
            held.set_at(store, overlay as usize, &path, &value, false)
        })
    }

    /// Like `set`, but a subject of a single-valued overlay keeps the values
    /// it holds beside this one, as its claims.
    #[napi(catch_unwind)]
    pub fn claim(
        &self,
        overlay: u32,
        path: Int32ArraySlice<'_>,
        value: String,
    ) -> napi::Result<()> {
        changing(self, |held, store| {
            held.set_at(store, overlay as usize, &path, &value, true)
        })
    }

    /// Values as `set` takes them, many in one call: per value its overlay,
    /// its path's length, its path, and the index of its JSON text in `texts`.
    #[napi(catch_unwind)]
    pub fn set_many(&self, rows: Int32ArraySlice<'_>, texts: Vec<String>) -> napi::Result<()> {
        changing(self, |held, store| held.set_many(store, &rows, &texts))
    }

    /// The number of a value, as JSON text, for `setValue`, so a text set on
    /// many subjects is read once.
    #[napi(catch_unwind)]
    pub fn value(&self, text: String) -> napi::Result<u32> {
        changing(self, |held, _| held.value(&text))
    }

    /// Like `set`, for a value `value` numbered.
    #[napi(catch_unwind)]
    pub fn set_value(
        &self,
        overlay: u32,
        path: Int32ArraySlice<'_>,
        value: u32,
    ) -> napi::Result<()> {
        changing(self, |held, store| {
            held.set_value(store, overlay as usize, &path, value)
        })
    }

    /// Starts an atomic batch, which `commit` keeps and `rollBack` drops.
    #[napi(catch_unwind)]
    pub fn begin(&self) -> napi::Result<()> {
        changing(self, |held, _| Ok(held.begin()?))?;
        locked(&self.bound).batching = true;
        Ok(())
    }

    #[napi(catch_unwind)]
    pub fn commit(&self) -> napi::Result<()> {
        changing(self, |held, _| Ok(held.commit()?))?;
        locked(&self.bound).batching = false;
        Ok(())
    }

    #[napi(catch_unwind)]
    pub fn roll_back(&self) -> napi::Result<()> {
        changing(self, |held, _| Ok(held.roll_back()?))?;
        locked(&self.bound).batching = false;
        Ok(())
    }

    /// How many subjects hold a value of `overlay`.
    #[napi(catch_unwind)]
    pub fn size(&self, overlay: u32) -> napi::Result<u32> {
        reading(self, |held| held.size(overlay as usize) as u32)
    }

    /// Whether the subject `path` holds a value of `overlay`.
    #[napi(catch_unwind)]
    pub fn holds(&self, overlay: u32, path: Int32ArraySlice<'_>) -> napi::Result<bool> {
        reading(self, |held| held.holds(overlay as usize, &path))
    }

    /// The values of `overlay` the subject `path` holds as a JSON array, a
    /// repeatable overlay's in the order of their canonical JSON; none for
    /// no value.
    #[napi(catch_unwind)]
    pub fn values(&self, overlay: u32, path: Int32ArraySlice<'_>) -> napi::Result<Option<String>> {
        reading(self, |held| {
            let values = held.values(overlay as usize, &path)?;
            let mut text = String::new();
            listed(held.pool(), &values, &mut text);
            Some(text)
        })
    }

    /// The subjects of `overlay` under the scope `prefix`, by their last node.
    #[napi(catch_unwind)]
    pub fn under(&self, overlay: u32, prefix: Int32ArraySlice<'_>) -> napi::Result<NativeUnder> {
        reading(self, |held| {
            let found = held.under(overlay as usize, &prefix);
            let nodes: Vec<i32> = found.iter().map(|(node, _)| *node).collect();
            let values = listed_all(
                held.pool(),
                found.iter().map(|(_, values)| values.as_slice()),
            );
            NativeUnder {
                nodes: nodes.into(),
                values,
            }
        })
    }

    /// Each subject's path of nodes, by scope, one after another.
    #[napi(catch_unwind)]
    #[allow(
        clippy::disallowed_types,
        reason = "handed to the host, never read from it"
    )]
    pub fn paths(&self, overlay: u32) -> napi::Result<Int32Array> {
        reading(self, |held| Int32Array::new(held.paths(overlay as usize)))
    }

    /// The values of `overlay` as their canonical JSON, each with the
    /// positions in `numbering` of its subject, one numbering numbers.
    #[napi(catch_unwind)]
    pub fn texts(
        &self,
        overlay: u32,
        numbering: &NativeNumbering,
    ) -> napi::Result<NativeHeldTexts> {
        let numbering = numbering.of_store(&self.store)?.clone();
        reading(self, |held| {
            let (positions, texts) = held.texts(overlay as usize, &numbering);
            NativeHeldTexts {
                positions: positions.into(),
                texts,
            }
        })
    }

    /// The values of `overlay` for an engine to take as those of `key`, in
    /// the numbering's positions; refuses a subject it does not number.
    #[napi(ts_return_type = "Promise<NativeOverlayValues>")]
    pub fn overlay_values(
        &self,
        overlay: u32,
        numbering: &NativeNumbering,
        key: String,
    ) -> napi::Result<Queued<StoreTask<NativeOverlayValues>>> {
        let (size, cuts) = numbering.extent();
        let numbering = numbering.of_store(&self.store)?.clone();
        let held = HeldValues(self.bound.clone());
        Ok(StoreTask::of(self.store.clone(), move |store| {
            let store = locked(store);
            unbroken(&store)?;
            if !store.store.intact(cuts, size) {
                return Err(thrown(Fail::Error(
                    "The store dropped nodes the numbering numbers".into(),
                )));
            }
            let values = held
                .reading(|held| held.values_at(&store.store, overlay as usize, &numbering))?
                .map_err(thrown)?;
            Ok(NativeOverlayValues {
                values: Arc::new(values),
                numbering,
                key,
            })
        }))
    }

    /// `from`'s values of its `overlay` as values of `into`, each node as `nodes` maps it.
    #[napi(catch_unwind)]
    pub fn copy(
        &self,
        from: &NativeHeld,
        overlay: u32,
        into: u32,
        nodes: Int32ArraySlice<'_>,
    ) -> napi::Result<()> {
        if Arc::ptr_eq(&self.bound, &from.bound) {
            return Err(invalid("Values copy into other values".into()));
        }
        let (store, other) = two_stores(&self.store, &from.store);
        unbroken(&store)?;
        let from_store = other.as_deref().unwrap_or(&store);
        unbroken(from_store)?;
        let source = locked(&from.bound);
        unbroken_values(&source)?;
        change_bound(self, &store.store, |held, store| {
            held.copy(
                store,
                &source.held,
                &from_store.store,
                overlay as usize,
                into as usize,
                &nodes,
            )
        })
    }

    /// Holds the loaded values of the subject `path` of `loaded`'s
    /// `loaded_overlay` as values of `overlay`, unless it holds that subject
    /// already; whether it did.
    #[napi(catch_unwind)]
    pub fn pull(
        &self,
        loaded: &NativeLoaded,
        loaded_overlay: u32,
        overlay: u32,
        path: Int32ArraySlice<'_>,
    ) -> napi::Result<bool> {
        with_loaded(self, loaded, |held, store, bound| {
            if held.holds(overlay as usize, &path) {
                return Ok(false);
            }
            let Some(positions) = bound.positions(&path) else {
                return Ok(false);
            };
            let Some(values) = bound.loaded.values(loaded_overlay as usize, &positions)? else {
                return Ok(false);
            };
            held.adopt(
                store,
                overlay as usize,
                &path,
                &bound.loaded.values,
                &values,
                &mut ValueCopies::default(),
            )?;
            Ok(true)
        })
    }

    /// Like `pull`, for every subject of `loaded_overlay` it does not hold
    /// yet, all or none; how many it pulled.
    #[napi(catch_unwind)]
    pub fn hold_loaded(
        &self,
        loaded: &NativeLoaded,
        loaded_overlay: u32,
        overlay: u32,
    ) -> napi::Result<u32> {
        with_loaded(self, loaded, |held, store, bound| {
            let loaded::Bound {
                loaded,
                numbering,
                spec,
                ..
            } = bound;
            let mut pulled = 0;
            let (mut nodes, mut copies) = (Vec::new(), ValueCopies::default());
            held.atomically(|held| {
                loaded.each_at(loaded_overlay as usize, &mut |pool, path, values| {
                    nodes_at(numbering, spec, path, &mut nodes)?;
                    let fresh =
                        held.pull(store, overlay as usize, &nodes, pool, values, &mut copies)?;
                    pulled += u32::from(fresh);
                    Ok(())
                })
            })?;
            Ok(pulled)
        })
    }

    /// The values of `loaded`'s `loaded_overlay`, read for `from`'s store,
    /// of subjects `from` does not hold in `from_overlay`, as values of
    /// `into`, each node as `nodes` maps it; all or none.
    #[napi(catch_unwind)]
    pub fn copy_loaded(
        &self,
        from: &NativeHeld,
        loaded: &NativeLoaded,
        loaded_overlay: u32,
        from_overlay: Option<u32>,
        into: u32,
        nodes: Int32ArraySlice<'_>,
    ) -> napi::Result<()> {
        if Arc::ptr_eq(&self.bound, &from.bound) {
            return Err(invalid("Values copy into other values".into()));
        }
        if !Arc::ptr_eq(&from.store, &loaded.store) {
            return Err(invalid("The overlays were read for another store".into()));
        }
        let (store, other) = two_stores(&self.store, &from.store);
        unbroken(&store)?;
        let from_store = other.as_deref().unwrap_or(&store);
        loaded.intact_in(from_store, None)?;
        let source = locked(&from.bound);
        unbroken_values(&source)?;
        let mut bound = locked(&self.bound);
        let mut read = locked(&loaded.bound);
        changing_loaded(&mut bound, loaded, &mut read, |held, bound| {
            let loaded::Bound {
                loaded,
                numbering,
                spec,
                ..
            } = bound;
            let (mut read_nodes, mut path, mut copies) =
                (Vec::new(), Vec::new(), ValueCopies::default());
            held.atomically(|held| {
                loaded.each_at(loaded_overlay as usize, &mut |pool, positions, values| {
                    nodes_at(numbering, spec, positions, &mut read_nodes)?;
                    if from_overlay.is_some_and(|at| source.held.holds(at as usize, &read_nodes)) {
                        return Ok(());
                    }
                    path.clear();
                    for &node in &read_nodes {
                        match nodes.get(node as usize) {
                            Some(&mapped) if mapped >= 0 => path.push(mapped),
                            _ => {
                                return Err(
                                    Fail::Error(format!("Node {node} is not reached")).into()
                                );
                            }
                        }
                    }
                    held.adopt(
                        &store.store,
                        into as usize,
                        &path,
                        pool,
                        values,
                        &mut copies,
                    )
                })
            })
        })
    }

    /// The store's micrograph with the values set, and those of `loaded`
    /// where none set stand for them, as text to read in pieces. `overlays`
    /// pairs each written overlay with its index in `loaded`'s.
    #[napi(ts_return_type = "Promise<NativeText>")]
    pub fn write(
        &self,
        loaded: Option<&NativeLoaded>,
        overlays: Vec<u32>,
    ) -> napi::Result<Queued<HeldWriteTask>> {
        Ok(Queued::new(HeldWriteTask {
            store: self.store.clone(),
            bound: self.bound.clone(),
            overlays: self.paired(loaded, &overlays)?,
            loaded: loaded.cloned(),
        }))
    }
}

impl NativeHeld {
    /// `overlays` as pairs of a written overlay and its index in `loaded`'s,
    /// refused unless `loaded` was read for its store.
    pub(crate) fn paired(
        &self,
        loaded: Option<&NativeLoaded>,
        overlays: &[u32],
    ) -> napi::Result<Vec<(usize, usize)>> {
        if !overlays.len().is_multiple_of(2) {
            return Err(invalid("Overlays are paired".into()));
        }
        if loaded.is_some_and(|loaded| !Arc::ptr_eq(&self.store, &loaded.store)) {
            return Err(invalid("The overlays were read for another store".into()));
        }
        Ok(overlays
            .chunks(2)
            .map(|pair| (pair[0] as usize, pair[1] as usize))
            .collect())
    }
}

pub struct HeldWriteTask {
    store: Shared,
    bound: Arc<Mutex<Bound>>,
    loaded: Option<NativeLoaded>,
    overlays: Vec<(usize, usize)>,
}

impl Task for HeldWriteTask {
    type Output = (Pieces, usize, usize);
    type JsValue = NativeText;

    fn compute(&mut self) -> napi::Result<(Pieces, usize, usize)> {
        let mut store = locked(&self.store);
        unbroken(&store)?;
        if let Some(loaded) = &self.loaded {
            loaded.intact_in(&store, None)?;
        }
        let mut bound = locked(&self.bound);
        unbroken_values(&bound)?;
        let bound = &mut *bound;
        let store = &mut store.store;
        let pieces = match &self.loaded {
            None => match panic::catch_unwind(AssertUnwindSafe(|| bound.held.write(store, None))) {
                Ok(written) => written.map_err(overlay_refused)?,
                // The store changes only by caching its numbering, which a panic leaves whole.
                Err(cause) => {
                    bound.broken = true;
                    return Err(failed("overlay writer", cause));
                }
            },
            Some(loaded) => {
                let overlays = &self.overlays;
                on_loaded(bound, loaded, &mut locked(&loaded.bound), |held, read| {
                    let beneath = Beneath {
                        loaded: &mut read.loaded,
                        numbering: &read.numbering,
                        overlays,
                    };
                    held.write(store, Some(beneath))
                })?
            }
        };
        Ok((pieces, store.size(), store.cuts()))
    }

    fn resolve(
        &mut self,
        _: Env,
        (pieces, size, cuts): (Pieces, usize, usize),
    ) -> napi::Result<NativeText> {
        Ok(NativeText::of(self.store.clone(), size, cuts, pieces))
    }
}

/// A micrograph's text, read a piece at a time.
#[napi]
pub struct NativeText {
    store: Shared,
    size: usize,
    cuts: usize,
    // None once a read panicked midway, leaving the rest torn, or once closed.
    pieces: Arc<Mutex<Option<Pieces>>>,
    closed: Arc<AtomicBool>,
}

impl NativeText {
    pub(crate) fn of(store: Shared, size: usize, cuts: usize, pieces: Pieces) -> NativeText {
        NativeText {
            store,
            size,
            cuts,
            pieces: Arc::new(Mutex::new(Some(pieces))),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }
}

#[napi]
impl NativeText {
    /// The next `size` UTF-16 code units, one fewer where a surrogate pair
    /// would straddle the end, or the rest; null past the end.
    #[napi(ts_return_type = "Promise<string | null>")]
    pub fn next(&self, size: u32) -> Queued<TextTask> {
        Queued::new(TextTask {
            store: self.store.clone(),
            size: self.size,
            cuts: self.cuts,
            pieces: self.pieces.clone(),
            closed: self.closed.clone(),
            units: size as usize,
        })
    }

    /// Drops what is left to write; every later read refuses.
    #[napi]
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        locked(&self.pieces).take();
    }
}

pub struct TextTask {
    store: Shared,
    size: usize,
    cuts: usize,
    pieces: Arc<Mutex<Option<Pieces>>>,
    closed: Arc<AtomicBool>,
    units: usize,
}

impl Task for TextTask {
    type Output = Option<String>;
    type JsValue = Option<String>;

    fn compute(&mut self) -> napi::Result<Option<String>> {
        let store = locked(&self.store);
        unbroken(&store)?;
        if !store.store.intact(self.cuts, self.size) {
            return Err(thrown(Fail::Error(
                "The store dropped nodes the text writes".into(),
            )));
        }
        let mut slot = locked(&self.pieces);
        if self.closed.load(Ordering::Acquire) {
            return Err(closed("text"));
        }
        let Some(pieces) = slot.as_mut() else {
            return Err(thrown(Fail::Error(
                "The text failed in an earlier read".into(),
            )));
        };
        panic::catch_unwind(AssertUnwindSafe(|| {
            pieces.next(store.store.records(), self.units)
        }))
        .map_err(|cause| {
            *slot = None;
            failed("writer", cause)
        })
    }

    fn resolve(&mut self, _: Env, piece: Option<String>) -> napi::Result<Option<String>> {
        Ok(piece)
    }
}
