//! `OpenAI` Codex (`codex` binary) provider.
//!
//! Drives `codex exec --json -c model=... -c reasoning_effort=...`,
//! reading the prompt from stdin. Codex emits JSONL events but, unlike
//! Claude or Cursor, does **not** stream per-token deltas — the
//! assistant's reply arrives in a single `item.completed` event at the
//! end. We forward that text as one [`crate::Event::Chunk`] so the
//! consumer's Output pane fills in one paint rather than typewriter-
//! style; the plumbing is identical, only the visual feel differs.

#![allow(clippy::needless_pass_by_value)] // run() ferries its args into a worker thread

use std::path::PathBuf;

use serde::Deserialize;

use crate::process::{ChunkParser, ParseOutcome, ProcessSpec, run as run_process};
use crate::{Handle, Model, Request, Sink};

const CODEX_BIN: &str = "codex";

/// Models known to work in `ChatGPT` auth-mode. The Codex backend
/// rejects every other id with `invalid_request_error`, so this curated
/// list keeps the picker honest. (We probed `gpt-5`, `gpt-5-codex`,
/// `o3`, `o4-mini`, `gpt-5.5-codex`, `gpt-5.6` — only `gpt-5.5` passes.)
const CHATGPT_MODELS: &[&str] = &["gpt-5.5"];

/// Models offered when the user is authenticated via `api_key`. Broader
/// curated list; the user can sidestep this by passing any other id
/// through `Request`/`run` directly.
const API_KEY_MODELS: &[&str] = &["gpt-5", "gpt-5-codex", "gpt-5.5", "o3", "o3-mini"];

pub(crate) fn models() -> Vec<Model> {
    let ids = if is_chatgpt_auth() {
        CHATGPT_MODELS
    } else {
        API_KEY_MODELS
    };
    ids.iter().copied().map(Model::from_id).collect()
}

/// Best-effort detection of Codex auth mode. Returns `true` on missing
/// or malformed auth file — the `ChatGPT` model surface is the more
/// restrictive one, so defaulting to it cannot expose a model that
/// would silently break a `ChatGPT` user.
fn is_chatgpt_auth() -> bool {
    let Some(home) = dirs::home_dir() else {
        return true;
    };
    let path: PathBuf = home.join(".codex").join("auth.json");
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return true;
    };
    serde_json::from_str::<AuthFile>(&raw)
        .ok()
        .and_then(|a| a.auth_mode)
        .is_none_or(|m| m == "chatgpt")
}

#[derive(Deserialize)]
struct AuthFile {
    auth_mode: Option<String>,
}

pub(crate) fn run(model: String, effort: String, request: Request, sink: Box<dyn Sink>) -> Handle {
    let spec = ProcessSpec {
        binary: CODEX_BIN,
        args: build_args(&model, &effort),
        stdin_payload: format_user_message(&request),
        parse_chunk: chunk_parser(),
        agent_label: "codex",
        cwd: Some("/tmp"),
        extra_env: Vec::new(),
    };
    run_process(spec, sink)
}

fn build_args(model: &str, effort: &str) -> Vec<String> {
    vec![
        "exec".into(),
        "--json".into(),
        "--skip-git-repo-check".into(),
        "--ephemeral".into(),
        // Skip ~/.codex/config.toml + ~/.codex/AGENTS.md walking.
        "--ignore-user-config".into(),
        // Skip user + project execpolicy `.rules` files.
        "--ignore-rules".into(),
        "-s".into(),
        "read-only".into(),
        "-c".into(),
        format!("model={model}"),
        "-c".into(),
        format!("reasoning_effort={effort}"),
    ]
}

fn format_user_message(request: &Request) -> String {
    let body = if request.source.trim().is_empty() {
        request.instruction.clone()
    } else {
        format!(
            "Instruction: {}\n\nSource:\n{}",
            request.instruction, request.source
        )
    };
    // Codex has no `--system-prompt` flag; bundle the system instruction
    // with the user message.
    format!("{}\n\n---\n\n{}", request.system_prompt, body)
}

fn chunk_parser() -> ChunkParser {
    Box::new(classify)
}

#[derive(Deserialize)]
struct OuterEvent<'a> {
    #[serde(rename = "type", borrow)]
    kind: &'a str,
    item: Option<Item>,
    message: Option<String>,
}

#[derive(Deserialize)]
struct Item {
    #[serde(rename = "type")]
    kind: String,
    text: Option<String>,
}

#[derive(Deserialize)]
struct InnerErrorEnvelope {
    error: Option<InnerError>,
}

#[derive(Deserialize)]
struct InnerError {
    message: Option<String>,
}

fn classify(line: &str) -> ParseOutcome {
    let Ok(outer) = serde_json::from_str::<OuterEvent<'_>>(line) else {
        return ParseOutcome::Skip;
    };
    match outer.kind {
        "item.completed" => match outer.item {
            Some(item) if item.kind == "agent_message" => match item.text {
                Some(t) => ParseOutcome::Chunk(t),
                None => ParseOutcome::Skip,
            },
            _ => ParseOutcome::Skip,
        },
        "error" => ParseOutcome::Error(extract_error_message(outer.message.as_deref())),
        _ => ParseOutcome::Skip,
    }
}

fn extract_error_message(raw: Option<&str>) -> String {
    let Some(raw) = raw else {
        return "codex returned an error event with no message".to_owned();
    };
    serde_json::from_str::<InnerErrorEnvelope>(raw)
        .ok()
        .and_then(|env| env.error.and_then(|e| e.message))
        .unwrap_or_else(|| raw.to_owned())
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    fn chunk_text(o: ParseOutcome) -> Option<String> {
        match o {
            ParseOutcome::Chunk(t) => Some(t),
            _ => None,
        }
    }

    #[test]
    fn parses_agent_message_text() {
        let line = r#"{"type":"item.completed","item":{"id":"item_0","type":"agent_message","text":"ok"}}"#;
        assert_eq!(chunk_text(classify(line)).as_deref(), Some("ok"));
    }

    #[test]
    fn ignores_thread_started() {
        let line = r#"{"type":"thread.started","thread_id":"abc"}"#;
        assert!(matches!(classify(line), ParseOutcome::Skip));
    }

    #[test]
    fn ignores_non_agent_message_items() {
        let line = r#"{"type":"item.completed","item":{"type":"tool_use","text":"x"}}"#;
        assert!(matches!(classify(line), ParseOutcome::Skip));
    }

    #[test]
    fn user_message_prepends_system_prompt() {
        let req = Request {
            system_prompt: "be terse".into(),
            instruction: "translate".into(),
            source: "hello".into(),
        };
        let msg = format_user_message(&req);
        assert!(msg.starts_with("be terse"));
        assert!(msg.contains("---"));
        assert!(msg.contains("Instruction: translate"));
        assert!(msg.contains("Source:\nhello"));
    }

    #[test]
    fn classify_extracts_error_event_message() {
        let line = r#"{"type":"error","message":"{\"type\":\"error\",\"status\":400,\"error\":{\"type\":\"invalid_request_error\",\"message\":\"The 'gpt-5' model is not supported when using Codex with a ChatGPT account.\"}}"}"#;
        match classify(line) {
            ParseOutcome::Error(msg) => {
                assert!(msg.contains("not supported"));
                assert!(msg.contains("ChatGPT account"));
            }
            _ => panic!("expected Error outcome"),
        }
    }

    #[test]
    fn classify_falls_back_to_raw_when_error_envelope_unparseable() {
        let line = r#"{"type":"error","message":"plain error string"}"#;
        match classify(line) {
            ParseOutcome::Error(msg) => assert_eq!(msg, "plain error string"),
            _ => panic!("expected Error outcome"),
        }
    }
}
