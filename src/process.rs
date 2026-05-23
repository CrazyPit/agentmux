//! Shared subprocess driver for stream-based CLI agents.
//!
//! Every agent we support follows the same shape: spawn the binary in
//! non-interactive mode, write the prompt to its stdin, read JSONL
//! events from its stdout, and forward each assistant-text fragment as
//! an [`Event::Chunk`]. The per-agent differences are isolated in
//! [`ProcessSpec`] (argv, stdin payload, per-line parser, cwd, env).

#![allow(clippy::needless_pass_by_value)] // worker-thread args cross the spawn boundary

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Instant;

use tracing::{debug, error, info, warn};

use crate::{Event, Handle, Sink};

/// Outcome of running an agent's per-line parser against one stdout line.
pub(crate) enum ParseOutcome {
    /// Carry-on: the line did not contain assistant text we care about.
    Skip,
    /// Emit this text as an [`Event::Chunk`].
    Chunk(String),
    /// The agent emitted a structured error event; surface this message
    /// to the user via [`Event::Error`] and stop reading further output.
    Error(String),
}

/// Parser that classifies a single stdout line. Mutable so the parser
/// can maintain per-stream state.
pub(crate) type ChunkParser = Box<dyn FnMut(&str) -> ParseOutcome + Send + 'static>;

/// Per-agent invocation recipe consumed by [`run`].
pub(crate) struct ProcessSpec {
    /// Binary name on `$PATH` (`claude`, `codex`, `cursor-agent`).
    pub binary: &'static str,
    /// `argv` excluding the binary itself.
    pub args: Vec<String>,
    /// Text written to the child's stdin before it is closed.
    pub stdin_payload: String,
    /// Per-line parser; see [`ChunkParser`].
    pub parse_chunk: ChunkParser,
    /// Short identifier (`"claude"` etc.) used in tracing output.
    pub agent_label: &'static str,
    /// Optional working directory for the child. Most agent CLIs walk
    /// from cwd upward looking for project context files
    /// (`CLAUDE.md`, `AGENTS.md`, `.git`, MCP configs…) and prepend
    /// whatever they find to the model's system prompt. Pointing cwd
    /// at a neutral path — typically `/tmp` — avoids the per-project
    /// context tax.
    pub cwd: Option<&'static str>,
    /// Extra environment variables for the child. The parent's env is
    /// inherited by default.
    pub extra_env: Vec<(&'static str, &'static str)>,
}

/// Spawn the subprocess described by `spec` on a worker thread,
/// streaming events into `sink`. Returns immediately.
pub(crate) fn run(spec: ProcessSpec, sink: Box<dyn Sink>) -> Handle {
    let child_slot: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
    let cancelled = Arc::new(AtomicBool::new(false));

    let child_for_cancel = Arc::clone(&child_slot);
    let cancelled_for_cancel = Arc::clone(&cancelled);

    let child_for_worker = Arc::clone(&child_slot);
    let cancelled_for_worker = Arc::clone(&cancelled);

    thread::spawn(move || run_generation(spec, sink, child_for_worker, cancelled_for_worker));

    Handle::new(Box::new(move || {
        cancelled_for_cancel.store(true, Ordering::SeqCst);
        let mut guard = child_for_cancel
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(mut child) = guard.take()
            && let Err(err) = child.kill()
        {
            warn!(%err, "failed to kill agent subprocess on cancel");
        }
    }))
}

fn run_generation(
    spec: ProcessSpec,
    sink: Box<dyn Sink>,
    child_slot: Arc<Mutex<Option<Child>>>,
    cancelled: Arc<AtomicBool>,
) {
    let started = Instant::now();
    info!(
        agent = spec.agent_label,
        bin = spec.binary,
        argc = spec.args.len(),
        stdin_len = spec.stdin_payload.len(),
        cwd = ?spec.cwd,
        envc = spec.extra_env.len(),
        args = ?spec.args,
        "spawning agent"
    );

    let mut child = match spawn(&spec) {
        Ok(c) => c,
        Err(err) => {
            error!(agent = spec.agent_label, %err, "spawn failed");
            sink.emit(Event::Error {
                message: format!("failed to spawn {}: {err}", spec.agent_label),
            });
            return;
        }
    };

    info!(agent = spec.agent_label, pid = child.id(), "agent started");

    if let Some(mut stdin) = child.stdin.take() {
        if let Err(err) = stdin.write_all(spec.stdin_payload.as_bytes()) {
            error!(agent = spec.agent_label, %err, "stdin write failed");
            sink.emit(Event::Error {
                message: format!("failed to write to {} stdin: {err}", spec.agent_label),
            });
            let _ = child.kill();
            return;
        }
        debug!(
            agent = spec.agent_label,
            stdin_len = spec.stdin_payload.len(),
            "wrote stdin"
        );
    }

    let Some(stdout) = child.stdout.take() else {
        sink.emit(Event::Error {
            message: format!("{} stdout was not captured", spec.agent_label),
        });
        let _ = child.kill();
        return;
    };

    {
        let mut guard = child_slot.lock().unwrap_or_else(PoisonError::into_inner);
        *guard = Some(child);
    }

    let outcome = drain_stdout(stdout, spec.parse_chunk, spec.agent_label, started, &*sink);
    info!(
        agent = spec.agent_label,
        line_count = outcome.line_count,
        chunk_count = outcome.chunk_count,
        had_error = outcome.provider_error.is_some(),
        elapsed_ms = started.elapsed().as_millis(),
        "stdout closed"
    );

    finalise(
        spec.agent_label,
        &child_slot,
        &cancelled,
        outcome.chunk_count,
        outcome.provider_error,
        &*sink,
    );
}

struct DrainOutcome {
    line_count: usize,
    chunk_count: usize,
    provider_error: Option<String>,
}

fn drain_stdout(
    stdout: ChildStdout,
    mut parse_chunk: ChunkParser,
    agent_label: &'static str,
    started: Instant,
    sink: &dyn Sink,
) -> DrainOutcome {
    let reader = BufReader::new(stdout);
    let mut line_count = 0usize;
    let mut chunk_count = 0usize;
    let mut provider_error: Option<String> = None;
    for line in reader.lines() {
        let Ok(raw) = line else {
            debug!(agent = agent_label, "stdout read ended");
            break;
        };
        line_count += 1;
        match parse_chunk(&raw) {
            ParseOutcome::Chunk(chunk) => {
                if chunk_count == 0 {
                    info!(
                        agent = agent_label,
                        elapsed_ms = started.elapsed().as_millis(),
                        "first chunk"
                    );
                }
                chunk_count += 1;
                sink.emit(Event::Chunk { text: chunk });
            }
            ParseOutcome::Error(msg) => {
                error!(agent = agent_label, %msg, "agent reported error event");
                provider_error = Some(msg);
                break;
            }
            ParseOutcome::Skip => {
                if line_count <= 3 {
                    debug!(
                        agent = agent_label,
                        line = %truncate(&raw, 200),
                        "non-delta stdout line"
                    );
                }
            }
        }
    }
    DrainOutcome {
        line_count,
        chunk_count,
        provider_error,
    }
}

fn finalise(
    agent_label: &'static str,
    child_slot: &Arc<Mutex<Option<Child>>>,
    cancelled: &Arc<AtomicBool>,
    chunk_count: usize,
    provider_error: Option<String>,
    sink: &dyn Sink,
) {
    let exit_status = {
        let mut guard = child_slot.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(child) = guard.as_mut() {
            if provider_error.is_some() {
                let _ = child.kill();
            }
            child.wait().ok()
        } else {
            None
        }
    };

    if cancelled.load(Ordering::SeqCst) {
        info!(agent = agent_label, "emitting cancelled");
        sink.emit(Event::Cancelled);
        return;
    }

    if let Some(msg) = provider_error {
        sink.emit(Event::Error { message: msg });
        return;
    }

    match exit_status {
        Some(s) if s.success() => {
            info!(agent = agent_label, chunk_count, "emitting done");
            sink.emit(Event::Done);
        }
        Some(s) => {
            error!(agent = agent_label, ?s, "agent exited non-zero");
            sink.emit(Event::Error {
                message: format!("{agent_label} exited with status {s}"),
            });
        }
        None => {
            sink.emit(Event::Error {
                message: format!("{agent_label} exited without status"),
            });
        }
    }
}

fn spawn(spec: &ProcessSpec) -> std::io::Result<Child> {
    let mut cmd = Command::new(spec.binary);
    cmd.args(&spec.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    if let Some(dir) = spec.cwd {
        cmd.current_dir(dir);
    }
    for (k, v) in &spec.extra_env {
        cmd.env(k, v);
    }
    cmd.spawn()
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        let mut end = max;
        while !s.is_char_boundary(end) && end > 0 {
            end -= 1;
        }
        format!("{}…", &s[..end])
    }
}
