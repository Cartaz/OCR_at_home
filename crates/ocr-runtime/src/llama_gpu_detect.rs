//! Discovery of `llama-server` and SYCL device probing matching `core/llama_gpu_detect.py`.
//!
//! The single source of truth is `llama-server --list-devices`.

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use ocr_core::engine::HardwareProbe;
use ocr_core::models::BackendStatus;
use regex::Regex;
use suite_process::build_sycl_env;

pub const GPU_OFFLOAD_ALL_LAYERS: u32 = 99;
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(15);

static SYCL_DEVICE_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?im)^[ \t]*(SYCL\d+)[ \t]*:[ \t]*(.*)$").expect("valid static SYCL regex")
});

fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
        .unwrap_or(false)
}

/// Locates the installed SYCL `llama-server` binary.
///
/// Order:
/// 1. `$GLM_OCR_LLAMA_SERVER` explicit override (if executable)
/// 2. `$XDG_DATA_HOME/glm-ocr/bin/llama-server` (native Rust install location)
/// 3. `<exe_dir>/llama-server`
/// 4. `<cwd>/.venv/bin/llama-server` and `<exe_dir>/../.venv/bin/llama-server`
/// 5. `~/Programmi/OCR_at_home/.venv/bin/llama-server` (existing user install compatibility)
/// 6. `llama-server` in `$PATH`
pub fn find_llama_server() -> Option<PathBuf> {
    if let Some(override_path) = std::env::var_os("GLM_OCR_LLAMA_SERVER") {
        let p = PathBuf::from(override_path);
        if is_executable(&p) {
            return Some(p);
        }
    }

    let home = std::env::var_os("HOME").map(PathBuf::from);
    let xdg_data = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|h| h.join(".local/share")));

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(data_dir) = &xdg_data {
        candidates.push(data_dir.join("glm-ocr/bin/llama-server"));
    }
    if let Ok(exe) = std::env::current_exe() {
        let resolved_exe = std::fs::canonicalize(&exe).unwrap_or(exe);
        if let Some(dir) = resolved_exe.parent() {
            candidates.push(dir.join("bin/llama-server"));
            candidates.push(dir.join("llama-server"));
            if let Some(parent) = dir.parent() {
                candidates.push(parent.join(".venv/bin/llama-server"));
                if let Some(grand) = parent.parent() {
                    candidates.push(grand.join(".venv/bin/llama-server"));
                }
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("bin/llama-server"));
        candidates.push(cwd.join(".venv/bin/llama-server"));
    }
    if let Some(h) = &home {
        candidates.push(h.join("Programmi/OCR_at_home/bin/llama-server"));
        candidates.push(h.join("Programmi/OCR_at_home/.venv/bin/llama-server"));
    }

    for candidate in candidates {
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }

    // Fallback to PATH.
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join("llama-server");
            if is_executable(&p) {
                return Some(p);
            }
        }
    }
    None
}

/// Builds the isolated SYCL runtime environment for invoking `server_path`.
pub fn sycl_runtime_env_for(server_path: Option<&Path>) -> HashMap<String, String> {
    let mut extra_libs: Vec<PathBuf> = Vec::new();
    if let Some(srv) = server_path
        && let Some(bin_dir) = srv.parent()
    {
        if let Some(prefix) = bin_dir.parent() {
            let sibling_lib = prefix.join("lib");
            if sibling_lib.is_dir() {
                extra_libs.push(sibling_lib);
            }
        }
        if bin_dir.is_dir() {
            extra_libs.push(bin_dir.to_path_buf());
        }
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        let data_lib = std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"))
            .join("glm-ocr/lib");
        if data_lib.is_dir() {
            extra_libs.push(data_lib);
        }
    }
    build_sycl_env(None, &extra_libs, true)
}

/// Parses `llama-server --list-devices` output for SYCL devices.
pub fn parse_sycl_devices(output: &str) -> Vec<String> {
    SYCL_DEVICE_LINE
        .captures_iter(output)
        .map(|cap| {
            let id = cap[1].to_ascii_uppercase();
            let desc = cap[2].trim();
            if desc.is_empty() {
                id
            } else {
                format!("{id}: {desc}")
            }
        })
        .collect()
}

/// Executes `<server_path> --list-devices` with bounded timeout and returns SYCL devices.
pub fn list_sycl_devices(server_path: &Path) -> Vec<String> {
    let env = sycl_runtime_env_for(Some(server_path));
    let mut child = match Command::new(server_path)
        .arg("--list-devices")
        .env_clear()
        .envs(&env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(err) => {
            tracing::warn!("llama-server --list-devices non eseguibile: {err}");
            return Vec::new();
        }
    };

    let deadline = Instant::now() + PROBE_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    tracing::warn!("llama-server --list-devices timeout dopo 15s");
                    return Vec::new();
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(err) => {
                tracing::warn!("Errore attesa llama-server --list-devices: {err}");
                return Vec::new();
            }
        }
    }

    let Ok(output) = child.wait_with_output() else {
        return Vec::new();
    };
    if !output.status.success() {
        tracing::warn!(
            "llama-server --list-devices terminato con codice {:?}",
            output.status.code()
        );
        return Vec::new();
    }

    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push_str(&String::from_utf8_lossy(&output.stderr));
    parse_sycl_devices(&combined)
}

/// Production `HardwareProbe` querying `llama-server --list-devices`.
#[derive(Debug, Default)]
pub struct SyclHardwareProbe;

impl HardwareProbe for SyclHardwareProbe {
    fn probe(&self) -> BackendStatus {
        let Some(server_path) = find_llama_server() else {
            return BackendStatus::new(false, "llama.cpp + SYCL (llama-server non installato)");
        };
        let devices = list_sycl_devices(&server_path);
        if let Some(first) = devices.first() {
            BackendStatus::new(true, format!("llama.cpp + {first}"))
        } else {
            BackendStatus::new(
                false,
                "llama.cpp presente, ma nessun device SYCL disponibile",
            )
        }
    }
}
