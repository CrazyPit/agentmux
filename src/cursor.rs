//! Cursor agent (`cursor-agent` binary) provider.
//!
//! Drives `cursor-agent --print --output-format stream-json
//! --stream-partial-output --mode ask --force ...`. Cursor uses model-
//! name suffixes (`-thinking`, `-high`, `-fast`, …) instead of a
//! separate effort flag, so this provider does not take an effort
//! parameter — pick the variant model instead.
//!
//! The user must run `cursor-agent login` once before any prompts will
//! resolve; otherwise the binary exits with an auth error which the
//! shared driver surfaces verbatim through [`crate::Event::Error`].
//!
//! # Stream format
//! With `--stream-partial-output` Cursor emits one `assistant` event per
//! partial fragment, each tagged with a `timestamp_ms`. After the last
//! partial it emits a final `assistant` event **without** `timestamp_ms`
//! that carries the full assembled text — re-emitting that would double
//! the output, so we skip it. For a one-shot response with no partials
//! we still emit the lone untimestamped event so short replies aren't
//! lost.

#![allow(clippy::needless_pass_by_value)] // run() ferries its args into a worker thread

use std::process::Command;

use serde::Deserialize;

use crate::process::{ChunkParser, ParseOutcome, ProcessSpec, run as run_process};
use crate::{Handle, Model, Request, Sink};

const CURSOR_BIN: &str = "cursor-agent";

const FALLBACK_MODELS: &[&str] = &["auto", "claude-4.5-sonnet"];

pub(crate) fn models() -> Vec<Model> {
    match list_models() {
        Ok(models) if !models.is_empty() => models,
        _ => FALLBACK_MODELS.iter().copied().map(Model::from_id).collect(),
    }
}

fn list_models() -> std::io::Result<Vec<Model>> {
    let output = Command::new(CURSOR_BIN).arg("models").output()?;
    if !output.status.success() {
        return Err(std::io::Error::other(format!(
            "cursor-agent models exited with {}",
            output.status
        )));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(parse_models(&text))
}

fn parse_models(text: &str) -> Vec<Model> {
    text.lines().filter_map(parse_model_line).collect()
}

fn parse_model_line(raw: &str) -> Option<Model> {
    let stripped = strip_ansi(raw);
    let line = stripped.trim();
    let (id_part, label) = line.split_once(" - ")?;
    let id = id_part.trim();
    // Real ids are single tokens (lower-case ASCII + digits + dashes/dots);
    // header lines like "Available models" contain spaces in their first
    // half and are excluded here.
    if id.is_empty() || id.contains(char::is_whitespace) {
        return None;
    }
    Some(Model {
        id: id.to_owned(),
        label: label.trim().to_owned(),
    })
}

/// Strip `ESC[...<letter>` CSI sequences from `s`. Cursor's CLI emits
/// `\x1b[2K\x1b[G` (clear-line + cursor-home) before some output even
/// when stdout is not a TTY; left in place they corrupt the parsed ids.
fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for inner in chars.by_ref() {
                if inner.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub(crate) fn run(model: String, request: Request, sink: Box<dyn Sink>) -> Handle {
    let spec = ProcessSpec {
        binary: CURSOR_BIN,
        args: build_args(&model),
        stdin_payload: format_user_message(&request),
        parse_chunk: chunk_parser(),
        agent_label: "cursor",
        cwd: Some("/tmp"),
        extra_env: Vec::new(),
    };
    run_process(spec, sink)
}

fn build_args(model: &str) -> Vec<String> {
    vec![
        "--print".into(),
        "--output-format".into(),
        "stream-json".into(),
        "--stream-partial-output".into(),
        // ask mode = read-only Q&A; the agent must not touch the
        // filesystem just to transform a snippet of text.
        "--mode".into(),
        "ask".into(),
        "--model".into(),
        model.into(),
        "--force".into(),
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
    format!("{}\n\n---\n\n{}", request.system_prompt, body)
}

fn chunk_parser() -> ChunkParser {
    let mut emitted_any = false;
    Box::new(move |line: &str| {
        let Some((text, has_timestamp)) = parse_assistant_text(line) else {
            return ParseOutcome::Skip;
        };
        if has_timestamp {
            emitted_any = true;
            ParseOutcome::Chunk(text)
        } else if emitted_any {
            ParseOutcome::Skip
        } else {
            emitted_any = true;
            ParseOutcome::Chunk(text)
        }
    })
}

#[derive(Deserialize)]
struct Event<'a> {
    #[serde(rename = "type", borrow)]
    kind: &'a str,
    message: Option<Message>,
    timestamp_ms: Option<u64>,
}

#[derive(Deserialize)]
struct Message {
    content: Option<Vec<Content>>,
}

#[derive(Deserialize)]
struct Content {
    #[serde(rename = "type")]
    kind: String,
    text: Option<String>,
}

fn parse_assistant_text(line: &str) -> Option<(String, bool)> {
    let ev: Event<'_> = serde_json::from_str(line).ok()?;
    if ev.kind != "assistant" {
        return None;
    }
    let blocks = ev.message?.content?;
    let joined: String = blocks
        .into_iter()
        .filter(|b| b.kind == "text")
        .filter_map(|b| b.text)
        .collect();
    if joined.is_empty() {
        return None;
    }
    Some((joined, ev.timestamp_ms.is_some()))
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_assistant_with_timestamp() {
        let line = r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"hi"}]},"timestamp_ms":123}"#;
        let (text, ts) = parse_assistant_text(line).unwrap();
        assert_eq!(text, "hi");
        assert!(ts);
    }

    #[test]
    fn parses_assistant_without_timestamp() {
        let line = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"final"}]}}"#;
        let (text, ts) = parse_assistant_text(line).unwrap();
        assert_eq!(text, "final");
        assert!(!ts);
    }

    #[test]
    fn ignores_user_echo() {
        let line = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"prompt"}]}}"#;
        assert!(parse_assistant_text(line).is_none());
    }

    fn chunk_text(o: ParseOutcome) -> Option<String> {
        match o {
            ParseOutcome::Chunk(t) => Some(t),
            _ => None,
        }
    }

    #[test]
    fn chunk_parser_emits_timestamped_then_skips_consolidation() {
        let mut parser = chunk_parser();
        let chunk1 = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"a"}]},"timestamp_ms":1}"#;
        let chunk2 = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"b"}]},"timestamp_ms":2}"#;
        let final_ev = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"ab"}]}}"#;
        assert_eq!(chunk_text(parser(chunk1)).as_deref(), Some("a"));
        assert_eq!(chunk_text(parser(chunk2)).as_deref(), Some("b"));
        assert!(chunk_text(parser(final_ev)).is_none());
    }

    #[test]
    fn chunk_parser_falls_back_to_single_event_with_no_timestamp() {
        let mut parser = chunk_parser();
        let only = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"hi"}]}}"#;
        assert_eq!(chunk_text(parser(only)).as_deref(), Some("hi"));
    }

    #[test]
    fn parses_models_listing_with_ids_and_labels() {
        let sample = "\
Available models

auto - Auto
composer-2-fast - Composer 2 Fast
claude-4.5-sonnet-thinking - Sonnet 4.5 Thinking

Tip: use --model <id> (or /model <id> in interactive mode) to switch.
";
        let models = parse_models(sample);
        assert_eq!(models.len(), 3);
        assert_eq!(models[0].id, "auto");
        assert_eq!(models[2].label, "Sonnet 4.5 Thinking");
    }

    #[test]
    fn parses_models_strips_terminal_control_prefixes() {
        let sample = "\x1b[2K\x1b[Gauto - Auto\n";
        let models = parse_models(sample);
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "auto");
    }
}
