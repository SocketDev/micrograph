use std::cell::RefCell;
use std::collections::VecDeque;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard};
use std::thread;

use napi::bindgen_prelude::ToNapiValue;
use napi::{Env, JsValue, Task, sys};
use napi_derive::napi;

use micrograph::Fail;

use crate::{failed, invalid, locked, thrown};

fn waited<'a, T>(ready: &Condvar, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
    ready
        .wait(guard)
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

const STACK_BYTES: usize = 8 << 20;

// A job computes on a worker, then hands back how to settle its promise,
// which it does once it no longer counts as running.
type Job = Box<dyn FnOnce() -> Settle + Send>;
type Settle = Box<dyn FnOnce()>;

struct Pool {
    state: Mutex<State>,
    ready: Condvar,
}

struct State {
    jobs: VecDeque<Job>,
    threads: usize,
    live: usize,
    running: usize,
}

static POOL: LazyLock<Pool> = LazyLock::new(|| Pool {
    state: Mutex::new(State {
        jobs: VecDeque::new(),
        threads: thread::available_parallelism().map_or(1, usize::from),
        live: 0,
        running: 0,
    }),
    ready: Condvar::new(),
});

impl Pool {
    fn queue(&'static self, job: Job) -> napi::Result<()> {
        let mut state = locked(&self.state);
        state.jobs.push_back(job);
        let spawned = self.spawn(&mut state);
        if spawned.is_err() && state.live == 0 {
            state.jobs.pop_back();
            return spawned;
        }
        self.ready.notify_one();
        Ok(())
    }

    // Workers start as work waits for them, so idle threads are never more than
    // what once ran at the same time.
    fn spawn(&'static self, state: &mut State) -> napi::Result<()> {
        while state.jobs.len() > state.live - state.running && state.live < state.threads {
            engine_thread(|| self.work())?;
            state.live += 1;
        }
        Ok(())
    }

    fn work(&self) {
        let mut state = locked(&self.state);
        loop {
            if state.live > state.threads {
                state.live -= 1;
                return;
            }
            let Some(job) = state.jobs.pop_front() else {
                state = waited(&self.ready, state);
                continue;
            };
            state.running += 1;
            drop(state);
            let settle = panic::catch_unwind(AssertUnwindSafe(job));
            locked(&self.state).running -= 1;
            if let Ok(settle) = settle {
                let _ = panic::catch_unwind(AssertUnwindSafe(settle));
            }
            state = locked(&self.state);
        }
    }
}

// The calls of one JS thread. Its teardown waits for those running, which may
// read its buffers, as Node waits for async work; those still queued never run.
struct Owner {
    calls: Mutex<Calls>,
    idle: Condvar,
}

struct Calls {
    running: usize,
    gone: bool,
}

thread_local! {
    static OWNER: RefCell<Option<(sys::napi_env, Arc<Owner>)>> = const { RefCell::new(None) };
    static RUNNING: RefCell<Option<Arc<Owner>>> = const { RefCell::new(None) };
}

/// Whether the JS thread of the task running here is tearing down: a task
/// that waits on it would keep that teardown waiting.
pub(crate) fn leaving() -> bool {
    RUNNING.with_borrow(|owner| {
        owner
            .as_ref()
            .is_some_and(|owner| locked(&owner.calls).gone)
    })
}

struct Entered<'a>(&'a Owner);

impl Drop for Entered<'_> {
    fn drop(&mut self) {
        let mut calls = locked(&self.0.calls);
        calls.running -= 1;
        if calls.running == 0 {
            self.0.idle.notify_all();
        }
    }
}

impl Owner {
    fn of(env: &Env) -> napi::Result<Arc<Owner>> {
        OWNER.with_borrow_mut(|owner| {
            if let Some((of, owner)) = owner
                && *of == env.raw()
            {
                return Ok(owner.clone());
            }
            let created = Arc::new(Owner {
                calls: Mutex::new(Calls {
                    running: 0,
                    gone: false,
                }),
                idle: Condvar::new(),
            });
            env.add_env_cleanup_hook(created.clone(), Owner::leave)?;
            *owner = Some((env.raw(), created.clone()));
            Ok(created)
        })
    }

    fn enter(&self) -> Option<Entered<'_>> {
        let mut calls = locked(&self.calls);
        if calls.gone {
            return None;
        }
        calls.running += 1;
        Some(Entered(self))
    }

    fn leave(self: Arc<Self>) {
        OWNER.with_borrow_mut(|owner| {
            if owner
                .as_ref()
                .is_some_and(|(_, held)| Arc::ptr_eq(held, &self))
            {
                *owner = None;
            }
        });
        let mut calls = locked(&self.calls);
        calls.gone = true;
        while calls.running > 0 {
            calls = waited(&self.idle, calls);
        }
    }
}

/// A task as `AsyncTask` runs it, on the engine's threads instead of libuv's.
pub struct Queued<T: Task> {
    task: T,
    alone: bool,
}

impl<T: Task> Queued<T> {
    pub fn new(task: T) -> Self {
        Queued { task, alone: false }
    }

    /// On a thread of its own: a task that waits on its JS thread must not
    /// hold one of the engine's, which that JS thread may be waiting on.
    pub fn alone(task: T) -> Self {
        Queued { task, alone: true }
    }
}

impl<T: Task + 'static> ToNapiValue for Queued<T> {
    unsafe fn to_napi_value(
        raw: sys::napi_env,
        Queued { mut task, alone }: Self,
    ) -> napi::Result<sys::napi_value> {
        let env = Env::from_raw(raw);
        let owner = Owner::of(&env)?;
        let (deferred, promise) = env.create_deferred::<T::JsValue, _>()?;
        let job: Job = Box::new(move || {
            let Some(entered) = owner.enter() else {
                return Box::new(|| {});
            };
            RUNNING.set(Some(owner.clone()));
            let computed = panic::catch_unwind(AssertUnwindSafe(|| task.compute()))
                .unwrap_or_else(|cause| Err(failed("task", cause)));
            RUNNING.set(None);
            drop(entered);
            Box::new(move || {
                deferred.resolve(move |env| {
                    let settled = match computed {
                        Ok(output) => task.resolve(env, output),
                        Err(error) => task.reject(env, error),
                    };
                    task.finally(env)?;
                    settled
                })
            })
        });
        if alone {
            engine_thread(move || {
                if let Ok(settle) = panic::catch_unwind(AssertUnwindSafe(job)) {
                    let _ = panic::catch_unwind(AssertUnwindSafe(settle));
                }
            })?;
        } else {
            POOL.queue(job)?;
        }
        Ok(promise.raw())
    }
}

/// Runs `work` on the engine's threads, its outcome unseen.
pub(crate) fn in_background(work: impl FnOnce() + Send + 'static) -> napi::Result<()> {
    POOL.queue(Box::new(move || {
        work();
        Box::new(|| {})
    }))
}

pub(crate) fn engine_thread(work: impl FnOnce() + Send + 'static) -> napi::Result<()> {
    thread::Builder::new()
        .name("micrograph".into())
        .stack_size(STACK_BYTES)
        .spawn(work)
        .map(drop)
        .map_err(|error| {
            thrown(Fail::Error(format!(
                "No thread for the engine's work: {error}"
            )))
        })
}

/// The engine's threads: how many may run at once, how many run now, and
/// the calls waiting for one.
#[napi(object, object_from_js = false)]
pub struct NativeEngineThreads {
    pub threads: u32,
    pub running: u32,
    pub queued: u32,
}

/// How many of the process's threads run engine work at once, every
/// engine's and store's in every JS thread together; one per CPU unless set.
/// Takes effect at once: calls already waiting go to the threads added, and a
/// thread past the number ends once its call does.
#[napi]
pub fn set_engine_threads(threads: f64) -> napi::Result<()> {
    if !(threads >= 1.0 && threads <= f64::from(u32::MAX) && threads.fract() == 0.0) {
        return Err(invalid(format!(
            "The engine's threads are a whole number from 1, not {threads}"
        )));
    }
    let pool = &*POOL;
    let mut state = locked(&pool.state);
    let before = std::mem::replace(&mut state.threads, threads as usize);
    let spawned = pool.spawn(&mut state);
    if spawned.is_err() {
        state.threads = before;
    }
    pool.ready.notify_all();
    spawned
}

#[napi]
pub fn engine_threads() -> NativeEngineThreads {
    let state = locked(&POOL.state);
    NativeEngineThreads {
        threads: state.threads as u32,
        running: state.running as u32,
        queued: state.jobs.len() as u32,
    }
}
