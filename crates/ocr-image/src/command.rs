//! Bounded execution of short-lived helper processes (Poppler, `llama-server --list-devices`).

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use ocr_core::cancellation::CancellationToken;
use ocr_core::errors::OcrError;
use rustix::process::{Pid, Signal, kill_process_group};

const POLL_INTERVAL: Duration = Duration::from_millis(10);
/// Diagnostics kept for error messages; the rest is drained and discarded.
const MAX_STDERR_BYTES: u64 = 64 * 1024;

/// Runs `command` to completion, killing it with its descendants on timeout or cancellation.
///
/// Both pipes are drained concurrently, so a child writing a lot of diagnostics can
/// never block on a full pipe.
pub fn run_bounded(
    mut command: Command,
    timeout: Duration,
    cancel_token: Option<&CancellationToken>,
) -> Result<Output, OcrError> {
    if let Some(tok) = cancel_token {
        tok.check()?;
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()?;

    let stdout = child.stdout.take();
    let stdout_reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        match stdout {
            Some(mut pipe) => pipe.read_to_end(&mut bytes).map(|_| bytes),
            None => Ok(bytes),
        }
    });
    let stderr = child.stderr.take();
    let stderr_reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = stderr {
            let _ = pipe.by_ref().take(MAX_STDERR_BYTES).read_to_end(&mut bytes);
            let _ = std::io::copy(&mut pipe, &mut std::io::sink());
        }
        bytes
    });

    let deadline = Instant::now() + timeout;
    let mut exited = None;
    let outcome = loop {
        if exited.is_none() {
            exited = match child.try_wait() {
                Ok(status) => status,
                Err(err) => break Err(OcrError::Io(err)),
            };
        }
        // A descendant may keep the pipes open after the child exited.
        if let Some(status) = exited
            && stdout_reader.is_finished()
            && stderr_reader.is_finished()
        {
            break Ok(status);
        }
        if Instant::now() >= deadline {
            break Err(OcrError::Runtime(format!(
                "nessuna risposta entro {} secondi",
                timeout.as_secs()
            )));
        }
        let cancelled = match cancel_token {
            Some(tok) => tok.wait(POLL_INTERVAL),
            None => {
                thread::sleep(POLL_INTERVAL);
                false
            }
        };
        if cancelled {
            break Err(OcrError::OperationCancelled);
        }
    };
    let status = match outcome {
        Ok(status) => status,
        Err(err) => {
            // The readers are not joined: they end by themselves once the pipes close.
            if let Some(group) = Pid::from_raw(child.id().cast_signed()) {
                let _ = kill_process_group(group, Signal::KILL);
            }
            let _ = child.wait();
            return Err(err);
        }
    };

    let stdout = stdout_reader
        .join()
        .map_err(|_| OcrError::Runtime("lettura output interrotta".to_string()))?;
    let stderr = stderr_reader.join().unwrap_or_default();
    Ok(Output {
        status,
        stdout: stdout?,
        stderr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", script]);
        cmd
    }

    #[test]
    fn noisy_stderr_does_not_block() {
        let out = run_bounded(
            shell("head -c 1000000 /dev/zero >&2; echo done"),
            Duration::from_secs(10),
            None,
        )
        .unwrap();
        assert_eq!(out.stdout, b"done\n");
        assert_eq!(out.stderr.len() as u64, MAX_STDERR_BYTES);
    }

    #[test]
    fn timeout_and_cancellation_kill_the_child() {
        let started = Instant::now();
        // The shell's own child keeps the pipes open.
        let err = run_bounded(
            shell("sleep 30; echo fine"),
            Duration::from_millis(100),
            None,
        );
        assert!(matches!(err, Err(OcrError::Runtime(_))));

        // So does a background process of a shell that already exited.
        let err = run_bounded(shell("sleep 30 &"), Duration::from_millis(100), None);
        assert!(matches!(err, Err(OcrError::Runtime(_))));

        let token = CancellationToken::new();
        let canceller = token.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            canceller.cancel();
        });
        let err = run_bounded(
            shell("sleep 30; echo fine"),
            Duration::from_secs(30),
            Some(&token),
        );
        assert!(matches!(err, Err(OcrError::OperationCancelled)));
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
