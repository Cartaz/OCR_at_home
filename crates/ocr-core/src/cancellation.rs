//! Cooperative thread-safe cancellation token matching `core/cancellation.py`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::errors::OcrError;

pub type CloserId = u64;
type CloserFn = Box<dyn FnOnce() + Send + 'static>;

struct Inner {
    state: Mutex<State>,
    cvar: Condvar,
    next_id: AtomicU64,
}

struct State {
    cancelled: bool,
    closers: HashMap<CloserId, CloserFn>,
}

/// Thread-safe cancellation token for one operation.
///
/// Registered closers run at most once during `cancel()` (or immediately if
/// registered after cancellation) so blocking HTTP/subprocess I/O can be
/// interrupted immediately.
#[derive(Clone)]
pub struct CancellationToken {
    inner: Arc<Inner>,
}

impl Default for CancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancellationToken {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(State {
                    cancelled: false,
                    closers: HashMap::new(),
                }),
                cvar: Condvar::new(),
                next_id: AtomicU64::new(1),
            }),
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.state.lock().map(|s| s.cancelled).unwrap_or(true)
    }

    pub fn cancel(&self) {
        let closers: Vec<CloserFn> = {
            let Ok(mut state) = self.inner.state.lock() else {
                return;
            };
            if state.cancelled {
                return;
            }
            state.cancelled = true;
            self.inner.cvar.notify_all();
            state.closers.drain().map(|(_, f)| f).collect()
        };

        for closer in closers {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(closer));
        }
    }

    pub fn check(&self) -> Result<(), OcrError> {
        if self.is_cancelled() {
            Err(OcrError::OperationCancelled)
        } else {
            Ok(())
        }
    }

    /// Waits up to `timeout` for cancellation; returns `true` if cancelled.
    pub fn wait(&self, timeout: Duration) -> bool {
        let Ok(mut state) = self.inner.state.lock() else {
            return true;
        };
        if state.cancelled {
            return true;
        }
        let deadline = Instant::now() + timeout;
        while !state.cancelled {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            if remaining.is_zero() {
                break;
            }
            let Ok((guard, res)) = self.inner.cvar.wait_timeout(state, remaining) else {
                return true;
            };
            state = guard;
            if res.timed_out() {
                break;
            }
        }
        state.cancelled
    }

    /// Registers a closer callback. If already cancelled, invokes it immediately.
    pub fn register_closer<F>(&self, closer: F) -> CloserId
    where
        F: FnOnce() + Send + 'static,
    {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let call_now = {
            let Ok(mut state) = self.inner.state.lock() else {
                return id;
            };
            if state.cancelled {
                true
            } else {
                state.closers.insert(id, Box::new(closer));
                return id;
            }
        };
        if call_now {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(closer));
        }
        id
    }

    pub fn unregister_closer(&self, id: CloserId) {
        if let Ok(mut state) = self.inner.state.lock() {
            state.closers.remove(&id);
        }
    }
}

impl std::fmt::Debug for CancellationToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CancellationToken")
            .field("is_cancelled", &self.is_cancelled())
            .finish()
    }
}
