//! The program's readiness check, `@health(ready)`, which the admin
//! server's `/readyz` calls while `main` runs (SPEC §12.9; see
//! [`crate::admin`]).

use super::Host;
use super::failure::explain;
use super::memory::read_string;
use super::threads::Threads;
use greent_wasmtime::wasmtime;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use wasmtime::{Module, Store};

/// Whether a run registers its readiness check for `/readyz` (SPEC §12.9):
/// set by the admin server before the run starts ([`enable_ready_checks`]),
/// and taken by the next `Runner::call` ([`register`]).
static READY_CHECKS: AtomicBool = AtomicBool::new(false);

/// The run whose readiness check `/readyz` calls, while its `main` runs:
/// set and cleared by `Runner::call` ([`register`], [`unregister`]), or by
/// a run on greent, and read by the admin server's thread
/// ([`has_ready_check`], [`call_ready_check`]).
static READY: Mutex<Option<Registered>> = Mutex::new(None);

/// A run with a readiness check.
#[derive(Clone)]
enum Registered {
    /// Each task an OS thread: the check is called on the admin server's.
    Threads(Arc<Threads>),
    /// On greent: the check is a green thread of its own.
    #[cfg(feature = "runner")]
    Greent(Arc<super::greent::Run>),
}

/// Takes the permission [`enable_ready_checks`] gave the run that starts.
pub(super) fn take_permission() -> bool {
    READY_CHECKS.swap(false, Ordering::SeqCst)
}

/// At the start of a call: whether this run gives `/readyz` its readiness
/// check (a recorded run has none), and if so, registers it while `main`
/// runs, when the run has threads to call it from. Takes the permission
/// [`enable_ready_checks`] gave, either way.
pub(super) fn register(module: &Module, replay: bool, threads: Option<&Arc<Threads>>) -> bool {
    let ready = take_permission()
        && !replay
        && module
            .exports()
            .any(|e| e.name() == crate::codegen::READY_EXPORT);
    if let (true, Some(t)) = (ready, threads) {
        *READY.lock().unwrap() = Some(Registered::Threads(t.clone()));
    }
    ready
}

/// Registers a run on greent, once greent has set it up.
#[cfg(feature = "runner")]
pub(super) fn register_greent(run: Arc<super::greent::Run>) {
    *READY.lock().unwrap() = Some(Registered::Greent(run));
}

/// When `main` has returned, for a call that [`register`]ed.
pub(super) fn unregister() {
    *READY.lock().unwrap() = None;
}

/// Lets the run that starts next give `/readyz` its readiness check.
pub fn enable_ready_checks() {
    READY_CHECKS.store(true, Ordering::SeqCst);
}

/// Whether the running program has a readiness check (`@health(ready)`).
pub fn has_ready_check() -> bool {
    READY.lock().unwrap().is_some()
}

/// Calls the program's readiness check, `@health(ready)`, on this thread,
/// in an instance of its own that shares the run's memory, as a spawned
/// task's thread does. Its `Result` is read and dropped here. `None` when
/// the program has none, or its run has ended.
pub fn call_ready_check() -> Option<Result<(), String>> {
    // (Without the runner feature only the first arm is there.)
    #[allow(clippy::infallible_destructuring_match)]
    let threads = match READY.lock().unwrap().clone()? {
        Registered::Threads(t) => t,
        #[cfg(feature = "runner")]
        Registered::Greent(run) => return super::greent::call_ready_check(&run),
    };
    if threads.stopping.load(Ordering::SeqCst) {
        return None;
    }
    let tid = threads.next_tid.fetch_add(1, Ordering::SeqCst);
    let mut store: Store<Host> = Store::new(
        &threads.core.engine,
        Host {
            echo: threads.echo,
            threads: Some(threads.clone()),
            tid: tid as u32,
            args: threads.args.clone(),
            name: "ready".into(),
            ..Host::default()
        },
    );
    super::scale::fill(&mut store, threads.max_work);
    // The end of the run interrupts it, as it does a task.
    store.set_epoch_deadline(1);
    store.epoch_deadline_trap();
    let result = (|| {
        let instance = threads
            .linker
            .instantiate(&mut store, &threads.core.module)
            .map_err(|e| format!("the readiness check could not start: {e}"))?;
        super::set_debug(&instance, &mut store, threads.debug);
        let check = instance
            .get_typed_func::<(), i32>(&mut store, crate::codegen::READY_EXPORT)
            .map_err(|e| format!("the readiness check could not start: {e}"))?;
        let r = match check.call(&mut store, ()) {
            Ok(r) => r,
            Err(e) => {
                let why = explain(&threads.core.wasm, &instance, &mut store, &e);
                return Err(format!("the readiness check failed: {why}"));
            }
        };
        // `Result[(), String]`: `[0] tag (0 Ok, 1 Err) | [8] the error`.
        let data = threads.memory.data();
        let word = |at: usize| -> Option<i32> {
            let cells = data.get(at..at + 4)?;
            // SAFETY: the check built the value and has returned.
            Some(i32::from_le_bytes(std::array::from_fn(|i| unsafe {
                *cells[i].get()
            })))
        };
        let at = r as u32 as usize;
        let outcome = match word(at) {
            Some(0) => Ok(()),
            _ => {
                let memory = instance.get_export(&mut store, "memory");
                let text = word(at + crate::typeck::ENUM_HEADER as usize)
                    .and_then(|p| read_string(&mut store, memory, i64::from(p)));
                Err(text.unwrap_or_else(|| "the readiness check gave Err".into()))
            }
        };
        if let Ok(drop) =
            instance.get_typed_func::<i32, ()>(&mut store, crate::codegen::READY_DROP_EXPORT)
        {
            let _ = drop.call(&mut store, r);
        }
        outcome
    })();
    // A transaction the check left open rolls back.
    crate::db::end_task(store.data().task.0);
    Some(result)
}
