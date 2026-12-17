//! Discovery of `llama-server` and SYCL device probing.
//!
//! The single source of truth is `llama-server --list-devices`.

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use ocr_core::cancellation::CancellationToken;
use ocr_core::engine::HardwareProbe;
use ocr_core::errors::OcrError;
use ocr_core::models::BackendStatus;
use ocr_image::run_bounded;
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
/// 2. `bin/llama-server` next to the running executable (`install.sh` layout)
/// 3. `$XDG_DATA_HOME/glm-ocr/bin/llama-server`
/// 4. `~/Programmi/OCR_at_home/bin/llama-server` (default `install.sh` location)
/// 5. `llama-server` next to the running executable, then in `$PATH`
pub fn find_llama_server() -> Option<PathBuf> {
    let exe_dir = std::env::current_exe()
        .map(|exe| std::fs::canonicalize(&exe).unwrap_or(exe))
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    server_candidates(
        var("GLM_OCR_LLAMA_SERVER").map(PathBuf::from),
        exe_dir,
        data_dir(),
        var("HOME").map(PathBuf::from),
        var("PATH"),
    )
    .into_iter()
    .find(|candidate| is_executable(candidate))
}

/// Returns every location to search, highest priority first.
fn server_candidates(
    override_path: Option<PathBuf>,
    exe_dir: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    home: Option<PathBuf>,
    path_var: Option<std::ffi::OsString>,
) -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = override_path.into_iter().collect();
    if let Some(dir) = &exe_dir {
        candidates.push(dir.join("bin/llama-server"));
    }
    if let Some(dir) = data_dir {
        candidates.push(dir.join("glm-ocr/bin/llama-server"));
    }
    if let Some(home) = home {
        candidates.push(home.join("Programmi/OCR_at_home/bin/llama-server"));
    }
    // In /usr/bin this may be any system build: private SYCL installs come first.
    if let Some(dir) = exe_dir {
        candidates.push(dir.join("llama-server"));
    }
    if let Some(path_var) = path_var {
        candidates.extend(std::env::split_paths(&path_var).map(|dir| dir.join("llama-server")));
    }
    candidates
}

fn data_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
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
    if let Some(data_dir) = data_dir() {
        let data_lib = data_dir.join("glm-ocr/lib");
        if data_lib.is_dir() {
            extra_libs.push(data_lib);
        }
    }
    let mut env = build_sycl_env(None, &extra_libs, true);
    // The app sets llama-server's options itself; the shell's must not change or break them.
    env.retain(|key, _| !key.starts_with("LLAMA_ARG_"));
    env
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
/// Fails only on cancellation.
pub fn list_sycl_devices(
    server_path: &Path,
    cancel_token: Option<&CancellationToken>,
) -> Result<Vec<String>, OcrError> {
    let mut command = Command::new(server_path);
    command
        .arg("--list-devices")
        .env_clear()
        .envs(sycl_runtime_env_for(Some(server_path)));
    let output = match run_bounded(command, PROBE_TIMEOUT, cancel_token) {
        Ok(output) => output,
        Err(OcrError::OperationCancelled) => return Err(OcrError::OperationCancelled),
        Err(err) => {
            tracing::warn!("llama-server --list-devices non riuscito: {err}");
            return Ok(Vec::new());
        }
    };
    if !output.status.success() {
        tracing::warn!(
            "llama-server --list-devices terminato con codice {:?}",
            output.status.code()
        );
        return Ok(Vec::new());
    }

    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push('\n');
    combined.push_str(&String::from_utf8_lossy(&output.stderr));
    Ok(parse_sycl_devices(&combined))
}

/// Production `HardwareProbe` querying `llama-server --list-devices`.
#[derive(Debug, Default)]
pub struct SyclHardwareProbe;

impl HardwareProbe for SyclHardwareProbe {
    fn probe(&self) -> BackendStatus {
        let Some(server_path) = find_llama_server() else {
            return BackendStatus::new(false, "llama.cpp + SYCL (llama-server non installato)");
        };
        let devices = list_sycl_devices(&server_path, None).unwrap_or_default();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_installs_win_over_system_ones() {
        let candidates = server_candidates(
            Some("/override".into()),
            Some("/opt/app".into()),
            Some("/data".into()),
            Some("/home/u".into()),
            Some("/usr/local/bin:/usr/bin".into()),
        );
        let expected: Vec<PathBuf> = [
            "/override",
            "/opt/app/bin/llama-server",
            "/data/glm-ocr/bin/llama-server",
            "/home/u/Programmi/OCR_at_home/bin/llama-server",
            "/opt/app/llama-server",
            "/usr/local/bin/llama-server",
            "/usr/bin/llama-server",
        ]
        .map(PathBuf::from)
        .to_vec();
        assert_eq!(candidates, expected);
    }
}
