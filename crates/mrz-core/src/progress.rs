//! Thread-local image-level progress sink (node 32 "sub" events).
//!
//! The Python Studio backend passes a `progress(a, b)` callback into each
//! image processor and forwards it as `{"type": "sub", "a": .., "b": ..}`
//! events. To keep the Rust processing signatures (and every parity caller)
//! unchanged, processors call [`tick`] (or the shared clone returned by
//! [`current_sink`], which is safe to use from the 2-thread rayon pool)
//! after each planned image; the task engine installs a sink on its worker
//! thread with [`with_sink`] that pushes the event. Without a sink (direct
//! library use, CLI `scan`, tests) `tick` is a cheap no-op.

use std::cell::RefCell;
use std::sync::{Arc, Mutex};

/// Shared sink handle: `Send + Sync` so `process_images` can report
/// completions from its rayon worker threads while the callback itself was
/// installed on the engine worker thread.
pub type Sink = Arc<Mutex<Box<dyn FnMut(usize, usize) + Send>>>;

thread_local! {
    static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
}

/// Run `f` with `sink` installed as this thread's image-progress sink.
/// Returns whatever `f` returns; the previous sink is restored afterwards
/// (nested use is safe).
pub fn with_sink<R>(sink: impl FnMut(usize, usize) + Send + 'static, f: impl FnOnce() -> R) -> R {
    let shared: Sink = Arc::new(Mutex::new(Box::new(sink)));
    let previous = SINK.with(|cell| cell.borrow_mut().replace(shared));
    let out = f();
    SINK.with(|cell| {
        *cell.borrow_mut() = previous;
    });
    out
}

/// Clone the current thread's sink handle, if any. Processors running jobs
/// on a rayon pool capture this before spawning and invoke it after each job.
pub fn current_sink() -> Option<Sink> {
    SINK.with(|cell| cell.borrow().clone())
}

/// Report image-level progress `(done, total)` to the current thread's sink.
/// No-op when no sink is installed.
pub fn tick(done: usize, total: usize) {
    if let Some(sink) = current_sink() {
        if let Ok(mut f) = sink.lock() {
            f(done, total);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tick_without_sink_is_a_noop_and_sink_restores() {
        tick(1, 2); // no sink installed -> no panic
        assert!(current_sink().is_none());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s2 = seen.clone();
        let out = with_sink(
            move |a, b| s2.lock().unwrap().push((a, b)),
            || {
                tick(1, 3);
                // A shared clone works from another thread (rayon worker).
                let shared = current_sink().expect("sink installed");
                let s3 = shared.clone();
                std::thread::spawn(move || {
                    let mut f = s3.lock().unwrap();
                    f(2, 3);
                })
                .join()
                .unwrap();
                let inner = Arc::new(Mutex::new(0usize));
                let i2 = inner.clone();
                with_sink(
                    move |a, b| *i2.lock().unwrap() += a + b,
                    || {
                        tick(2, 3);
                    },
                );
                assert_eq!(*inner.lock().unwrap(), 5);
                tick(3, 3);
                42
            },
        );
        assert_eq!(out, 42);
        assert_eq!(*seen.lock().unwrap(), vec![(1, 3), (2, 3), (3, 3)]);
        tick(1, 1); // outer sink restored to None
        assert_eq!(*seen.lock().unwrap(), vec![(1, 3), (2, 3), (3, 3)]);
    }
}
