//! Single instance per user: a second launch shows the window of the first and exits.
//!
//! Two instances would each load the model, exhausting the memory shared with the GPU.

use std::fs;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use suite_platform::{FileLock, PlatformError};

/// How long to wait for an instance that is shutting down (it may have to stop a batch, a
/// hardware probe and the server).
const HANDOVER_TIMEOUT: Duration = Duration::from_secs(60);

pub enum Acquired {
    /// This process is the only instance.
    Primary(InstanceGuard),
    /// Another instance is running and was asked to show its window.
    AlreadyRunning,
    /// Another instance holds the lock but never answered nor exited.
    Unresponsive,
}

pub struct InstanceGuard {
    socket_path: PathBuf,
    listener: Option<UnixListener>,
    _lock: FileLock,
}

/// Returns the directory for the lock and the socket, private to the user.
pub fn runtime_dir(fallback: &Path) -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(|dir| PathBuf::from(dir).join("glm-ocr"))
        .unwrap_or_else(|| fallback.join("run"))
}

pub fn acquire(dir: &Path) -> Result<Acquired, PlatformError> {
    acquire_within(dir, HANDOVER_TIMEOUT)
}

fn acquire_within(dir: &Path, timeout: Duration) -> Result<Acquired, PlatformError> {
    let socket_path = dir.join("instance.sock");
    let deadline = Instant::now() + timeout;
    loop {
        match FileLock::try_acquire(&dir.join("instance.lock")) {
            Ok(lock) => {
                // Holding the lock, any socket left here is stale.
                let _ = fs::remove_file(&socket_path);
                let listener = UnixListener::bind(&socket_path)?;
                return Ok(Acquired::Primary(InstanceGuard {
                    socket_path,
                    listener: Some(listener),
                    _lock: lock,
                }));
            }
            Err(PlatformError::LockBusy(_)) => {}
            Err(err) => return Err(err),
        }
        if UnixStream::connect(&socket_path).is_ok() {
            return Ok(Acquired::AlreadyRunning);
        }
        if Instant::now() >= deadline {
            return Ok(Acquired::Unresponsive);
        }
        thread::sleep(Duration::from_millis(100));
    }
}

impl InstanceGuard {
    /// Calls `activate` whenever another launch is attempted; stops when it returns false.
    pub fn on_activate(&mut self, activate: impl Fn() -> bool + Send + 'static) {
        let Some(listener) = self.listener.take() else {
            return;
        };
        let spawned = thread::Builder::new()
            .name("instance".to_string())
            .spawn(move || {
                for connection in listener.incoming() {
                    if connection.is_ok() && !activate() {
                        break;
                    }
                }
            });
        if let Err(err) = spawned {
            tracing::warn!("Ascolto seconde istanze non avviato: {err}");
        }
    }

    /// Makes new launches wait for this instance to exit instead of activating it.
    pub fn stop_listening(&self) {
        let _ = fs::remove_file(&self.socket_path);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn second_launch_activates_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let Acquired::Primary(mut first) = acquire(dir.path()).unwrap() else {
            panic!("first launch must be primary");
        };
        // Launched before the first instance is ready: the request is not lost.
        assert!(matches!(
            acquire(dir.path()).unwrap(),
            Acquired::AlreadyRunning
        ));
        let (tx, rx) = mpsc::channel();
        first.on_activate(move || tx.send(()).is_ok());
        assert!(matches!(
            acquire(dir.path()).unwrap(),
            Acquired::AlreadyRunning
        ));
        for _ in 0..2 {
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
        }
    }

    #[test]
    fn launch_during_shutdown_takes_over() {
        let dir = tempfile::tempdir().unwrap();
        let Acquired::Primary(first) = acquire(dir.path()).unwrap() else {
            panic!("first launch must be primary");
        };
        first.stop_listening();
        assert!(matches!(
            acquire_within(dir.path(), Duration::ZERO).unwrap(),
            Acquired::Unresponsive
        ));
        let closing = thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            drop(first);
        });
        assert!(matches!(acquire(dir.path()).unwrap(), Acquired::Primary(_)));
        closing.join().unwrap();
    }

    #[test]
    fn stale_socket_does_not_block_startup() {
        let dir = tempfile::tempdir().unwrap();
        drop(UnixListener::bind(dir.path().join("instance.sock")).unwrap());
        assert!(matches!(
            acquire_within(dir.path(), Duration::ZERO).unwrap(),
            Acquired::Primary(_)
        ));
    }
}
