//! Rotating file + stdout tracing setup matching `main.py::setup_logging`.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
const BACKUP_COUNT: usize = 3;

#[derive(Clone)]
struct RotatingFileWriter {
    path: PathBuf,
    inner: Arc<Mutex<Option<File>>>,
}

impl RotatingFileWriter {
    fn new(path: PathBuf) -> Self {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok();
        Self {
            path,
            inner: Arc::new(Mutex::new(file)),
        }
    }

    fn rotate_if_needed(&self, file_slot: &mut Option<File>) {
        let len = fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        if len < MAX_LOG_BYTES {
            return;
        }
        *file_slot = None;
        for idx in (1..=BACKUP_COUNT).rev() {
            let dst = backup_path(&self.path, idx);
            let src = if idx == 1 {
                self.path.clone()
            } else {
                backup_path(&self.path, idx - 1)
            };
            if src.exists() {
                let _ = fs::rename(&src, &dst);
            }
        }
        *file_slot = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .ok();
    }
}

fn backup_path(base: &Path, idx: usize) -> PathBuf {
    let mut s = base.as_os_str().to_os_string();
    s.push(format!(".{idx}"));
    PathBuf::from(s)
}

struct DualWriteGuard {
    writer: RotatingFileWriter,
}

impl Write for DualWriteGuard {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let _ = io::stdout().write_all(buf);
        if let Ok(mut guard) = self.writer.inner.lock() {
            self.writer.rotate_if_needed(&mut guard);
            if let Some(file) = guard.as_mut() {
                let _ = file.write_all(buf);
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let _ = io::stdout().flush();
        if let Ok(mut guard) = self.writer.inner.lock()
            && let Some(file) = guard.as_mut()
        {
            let _ = file.flush();
        }
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for RotatingFileWriter {
    type Writer = DualWriteGuard;

    fn make_writer(&'a self) -> Self::Writer {
        DualWriteGuard {
            writer: self.clone(),
        }
    }
}

struct LocalClockTimer;

impl tracing_subscriber::fmt::time::FormatTime for LocalClockTimer {
    fn format_time(&self, w: &mut tracing_subscriber::fmt::format::Writer<'_>) -> std::fmt::Result {
        let now = jiff::Zoned::now();
        write!(w, "{}", now.strftime("%H:%M:%S"))
    }
}

pub fn init_logging(log_path: PathBuf) {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        tracing_subscriber::EnvFilter::new("info,wgpu=warn,iced=warn,naga=warn")
    });
    let writer = RotatingFileWriter::new(log_path);
    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_timer(LocalClockTimer)
        .with_writer(writer);
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(fmt_layer)
        .try_init();
}
