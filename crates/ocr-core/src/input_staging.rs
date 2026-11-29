//! Session-owned transient input staging (clipboard PNGs) matching `core/input_staging.py`.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use rustix::fs::{FlockOperation, flock};

use crate::errors::OcrError;

const SESSION_PREFIX: &str = "session-";
const CREATING_PREFIX: &str = ".creating-";
const LOCK_NAME: &str = ".owner.lock";
const LEGACY_STALE: Duration = Duration::from_secs(24 * 3600);
const CREATING_STALE: Duration = Duration::from_secs(3600);

struct StagingState {
    session_dir: Option<PathBuf>,
    _lock_file: Option<File>,
    shutdown: bool,
}

/// Owns temporary OCR input files (clipboard images) for one session.
///
/// Each session directory is created under `.creating-*`, locked via `flock(2)`,
/// and atomically renamed to `session-*` so concurrent purges never observe an
/// unlocked live session.
pub struct InputStaging {
    root: PathBuf,
    max_bytes: usize,
    state: Mutex<StagingState>,
}

impl InputStaging {
    pub fn new(root: PathBuf, max_bytes: usize) -> Self {
        Self {
            root,
            max_bytes,
            state: Mutex::new(StagingState {
                session_dir: None,
                _lock_file: None,
                shutdown: false,
            }),
        }
    }

    pub fn session_dir(&self) -> Option<PathBuf> {
        self.state.lock().ok().and_then(|s| s.session_dir.clone())
    }

    pub fn stage_png(&self, data: &[u8]) -> Result<PathBuf, OcrError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| OcrError::Runtime("Input staging lock poisoned".to_string()))?;
        if guard.shutdown {
            return Err(OcrError::Runtime("Input staging già arrestato".to_string()));
        }
        if data.is_empty() {
            return Err(OcrError::InvalidValue(
                "Immagine clipboard vuota".to_string(),
            ));
        }
        if data.len() > self.max_bytes {
            return Err(OcrError::InvalidValue(format!(
                "Immagine clipboard oltre il limite di {} MB",
                self.max_bytes / (1024 * 1024)
            )));
        }

        let session_dir = self.ensure_session_dir_locked(&mut guard)?;
        let mut tmp = tempfile::Builder::new()
            .prefix("clipboard-")
            .suffix(".png")
            .tempfile_in(&session_dir)?;
        tmp.write_all(data)?;
        tmp.flush()?;
        let (_file, path) = tmp.keep().map_err(|e| OcrError::Io(e.error))?;
        Ok(fs::canonicalize(&path).unwrap_or(path))
    }

    fn ensure_session_dir_locked(&self, guard: &mut StagingState) -> Result<PathBuf, OcrError> {
        if let Some(dir) = &guard.session_dir {
            return Ok(dir.clone());
        }
        fs::create_dir_all(&self.root)?;
        let staging_dir = tempfile::Builder::new()
            .prefix(CREATING_PREFIX)
            .tempdir_in(&self.root)?
            .keep();

        let lock_path = staging_dir.join(LOCK_NAME);
        let lock_file = match OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&lock_path)
        {
            Ok(f) => f,
            Err(err) => {
                let _ = fs::remove_dir_all(&staging_dir);
                return Err(OcrError::Io(err));
            }
        };

        if let Err(err) = flock(&lock_file, FlockOperation::NonBlockingLockExclusive) {
            drop(lock_file);
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(OcrError::Io(std::io::Error::from(err)));
        }

        let suffix = staging_dir
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix(CREATING_PREFIX))
            .unwrap_or("active");
        let session_dir = self.root.join(format!("{SESSION_PREFIX}{suffix}"));
        if let Err(err) = fs::rename(&staging_dir, &session_dir) {
            drop(lock_file);
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(OcrError::Io(err));
        }

        guard._lock_file = Some(lock_file);
        guard.session_dir = Some(session_dir.clone());
        Ok(session_dir)
    }

    /// Removes session directories whose owning process no longer holds the lock.
    pub fn purge_orphaned_sessions(&self) -> usize {
        if !self.root.is_dir() {
            return 0;
        }
        let own_dir = self.session_dir();
        let Ok(entries) = fs::read_dir(&self.root) else {
            return 0;
        };

        let now = SystemTime::now();
        let mut removed = 0usize;

        for entry in entries.flatten() {
            let candidate = entry.path();
            let Some(name) = candidate.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with(SESSION_PREFIX) {
                if !candidate.is_dir() || own_dir.as_deref() == Some(candidate.as_path()) {
                    continue;
                }
                let lock_path = candidate.join(LOCK_NAME);
                match OpenOptions::new().read(true).write(true).open(&lock_path) {
                    Ok(lock_file) => {
                        if flock(&lock_file, FlockOperation::NonBlockingLockExclusive).is_ok() {
                            let _ = fs::remove_dir_all(&candidate);
                            removed += 1;
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        // Legacy lockless session dir: only purge once clearly stale (>24h).
                        if is_older_than(&candidate, now, LEGACY_STALE) {
                            let _ = fs::remove_dir_all(&candidate);
                            removed += 1;
                        }
                    }
                    Err(_) => continue,
                }
            } else if name.starts_with(CREATING_PREFIX)
                && is_older_than(&candidate, now, CREATING_STALE)
            {
                let _ = fs::remove_dir_all(&candidate);
                removed += 1;
            }
        }

        if removed > 0 {
            tracing::info!("Rimosse {removed} sessioni di input orfane");
        }
        removed
    }

    /// Removes every transient input owned by this session. Idempotent.
    pub fn shutdown(&self) {
        let Ok(mut guard) = self.state.lock() else {
            return;
        };
        if guard.shutdown {
            return;
        }
        guard.shutdown = true;
        if let Some(dir) = guard.session_dir.take() {
            let _ = fs::remove_dir_all(&dir);
        }
        guard._lock_file = None;
    }
}

impl Drop for InputStaging {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn is_older_than(path: &Path, now: SystemTime, threshold: Duration) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    now.duration_since(modified)
        .is_ok_and(|age| age > threshold)
}
