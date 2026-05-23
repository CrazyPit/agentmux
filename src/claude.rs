//! Claude Code (`claude` binary) provider.
//!
//! Drives `claude --print --output-format stream-json
//! --include-partial-messages --verbose ...`, parses the JSONL output
//! and re-emits per-token deltas as [`crate::Event::Chunk`]. The user
//! is expected to be logged in interactively with `claude /login` once.
//! We deliberately do **not** pass `--bare` — that strips keychain auth
//! and refuses to run on a subscription account.

#![allow(clippy::needless_pass_by_value)] // run() ferries its args into a worker thread

use serde::Deserialize;

use crate::process::{ChunkParser, ParseOutcome, ProcessSpec, run as run_process};
use crate::{Handle, Model, Request, Sink};

const CLAUDE_BIN: &str = "claude";

const CURATED_MODELS: &[&str] = &["opus", "sonnet", "haiku"];

pub(crate) fn models() -> Vec<Model> {
    CURATED_MODELS.iter().copied().map(Model::from_id).collect()
}

pub(crate) fn run(model: String, effort: String, request: Request, sink: Box<dyn Sink>) -> Handle {
    let spec = ProcessSpec {
        binary: CLAUDE_BIN,
        args: build_args(&model, &effort, &request.system_prompt),
        stdin_payload: format_user_message(&request),
        parse_chunk: chunk_parser(),
        agent_label: "claude",
        // Neutral cwd avoids walking up looking for project CLAUDE.md,
        // .mcp.json, .claude/, etc.
        cwd: Some("/tmp"),
        extra_env: cold_start_env(),
    };
    run_process(spec, sink)
}

fn build_args(model: &str, effort: &str, system_prompt: &str) -> Vec<String> {
    vec![
        "--print".into(),
        "--model".into(),
        model.into(),
        "--effort".into(),
        effort.into(),
        "--no-session-persistence".into(),
        // Disable every built-in tool — pure text transform.
        "--tools".into(),
        String::new(),
        // Skip skills.
        "--disable-slash-commands".into(),
        // No MCP servers (the empty schema is the documented "none";
        // plain `{}` is rejected with "does not adhere to MCP server
        // configuration schema").
        "--strict-mcp-config".into(),
        "--mcp-config".into(),
        r#"{"mcpServers":{}}"#.into(),
        // Only user-level settings file; skip project / local.
        "--setting-sources".into(),
        "user".into(),
        "--output-format".into(),
        "stream-json".into(),
        "--include-partial-messages".into(),
        "--verbose".into(),
        "--system-prompt".into(),
        system_prompt.into(),
    ]
}

/// Env vars that shave further milliseconds off cold-start by skipping
/// optional context-loading paths inside Claude Code itself. Documented
/// in <https://code.claude.com/docs/en/env-vars>.
fn cold_start_env() -> Vec<(&'static str, &'static str)> {
    vec![
        ("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1"),
        ("CLAUDE_CODE_DISABLE_GIT_INSTRUCTIONS", "1"),
        ("CLAUDE_CODE_DISABLE_OFFICIAL_MARKETPLACE_AUTOINSTALL", "1"),
        ("CLAUDE_CODE_DISABLE_POLICY_SKILLS", "1"),
    ]
}

fn format_user_message(request: &Request) -> String {
    if request.source.trim().is_empty() {
        request.instruction.clone()
    } else {
        format!(
            "Instruction: {}\n\nSource:\n{}",
            request.instruction, request.source
        )
    }
}

fn chunk_parser() -> ChunkParser {
    Box::new(|line: &str| match parse_text_delta(line) {
        Some(text) => ParseOutcome::Chunk(text),
        None => ParseOutcome::Skip,
    })
}

#[derive(Deserialize)]
struct OuterEvent<'a> {
    #[serde(rename = "type", borrow)]
    kind: &'a str,
    #[serde(borrow)]
    event: Option<InnerEvent<'a>>,
}

#[derive(Deserialize)]
struct InnerEvent<'a> {
    #[serde(rename = "type", borrow)]
    kind: &'a str,
    delta: Option<Delta>,
}

#[derive(Deserialize)]
struct Delta {
    #[serde(rename = "type")]
    kind: String,
    text: Option<String>,
}

fn parse_text_delta(line: &str) -> Option<String> {
    let outer: OuterEvent<'_> = serde_json::from_str(line).ok()?;
    if outer.kind != "stream_event" {
        return None;
    }
    let inner = outer.event?;
    if inner.kind != "content_block_delta" {
        return None;
    }
    let delta = inner.delta?;
    if delta.kind != "text_delta" {
        return None;
    }
    delta.text
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_text_delta_line() {
        let line = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"hello"}},"session_id":"x","uuid":"y"}"#;
        assert_eq!(parse_text_delta(line).as_deref(), Some("hello"));
    }

    #[test]
    fn ignores_non_stream_events() {
        let line = r#"{"type":"system","subtype":"init"}"#;
        assert!(parse_text_delta(line).is_none());
    }

    #[test]
    fn ignores_garbage_lines() {
        assert!(parse_text_delta("").is_none());
        assert!(parse_text_delta("not json").is_none());
        assert!(parse_text_delta("{}").is_none());
    }

    #[test]
    fn user_message_includes_source_block() {
        let req = Request {
            system_prompt: "sys".into(),
            instruction: "Translate".into(),
            source: "Hello".into(),
        };
        assert_eq!(
            format_user_message(&req),
            "Instruction: Translate\n\nSource:\nHello"
        );
    }

    #[test]
    fn user_message_omits_empty_source() {
        let req = Request {
            system_prompt: "sys".into(),
            instruction: "write a haiku".into(),
            source: String::new(),
        };
        assert_eq!(format_user_message(&req), "write a haiku");
    }

    #[test]
    fn user_message_treats_whitespace_source_as_empty() {
        let req = Request {
            system_prompt: "sys".into(),
            instruction: "say hi".into(),
            source: "   \n\t  ".into(),
        };
        assert_eq!(format_user_message(&req), "say hi");
    }
}
