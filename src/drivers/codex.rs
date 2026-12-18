//! OpenAI's Codex: `codex exec`.
//!
//! Codex prints an answer whole and not in pieces, so it arrives as one [`Signal::Text`].

use serde::Deserialize;

use super::{Invocation, Reader, Signal, owned};
use crate::Job;

const ARGUMENTS: [&str; 11] = [
    "exec",
    "--json",
    "--skip-git-repo-check",
    "--ephemeral",
    // Without the user's settings and rules.
    "--ignore-user-config",
    "--ignore-rules",
    // A setting Codex does not know is an error. Otherwise it is ignored, and nobody notices that the
    // effort has no effect.
    "--strict-config",
    "--sandbox=read-only",
    // Both connect to servers at every start, for tools nobody asked for.
    "--disable=apps",
    "--disable=plugins",
    "--config=web_search=\"disabled\"",
];

pub(super) fn invocation(job: &Job) -> Invocation {
    let mut arguments = owned(&ARGUMENTS);
    arguments.extend(["--model".to_owned(), job.model.clone()]);
    arguments.push(setting("developer_instructions", &job.prompt.system));
    if let Some(effort) = &job.effort {
        arguments.push(setting("model_reasoning_effort", effort));
    }
    Invocation {
        arguments,
        environment: &[],
        input: job.prompt.message(),
        reader: reader(),
    }
}

/// The value is read as TOML. A JSON string is a TOML string too, except for the one character TOML
/// wants escaped and JSON does not.
fn setting(name: &str, value: &str) -> String {
    let value = serde_json::Value::from(value)
        .to_string()
        .replace('\u{7f}', "\\u007F");
    format!("--config={name}={value}")
}

fn reader() -> Reader {
    let mut answer = None;
    let mut trouble = None;
    Box::new(move |line| {
        let Ok(line) = serde_json::from_str::<Line>(line) else {
            return Vec::new();
        };
        match line {
            // Before the answer the model may say what it is going to do. The last message counts.
            Line::ItemCompleted {
                item: Item::AgentMessage { text },
            } => {
                answer = Some(text);
                Vec::new()
            }
            // Not the end: Codex reports every lost connection this way and goes on.
            Line::Error { message } => {
                let reason = readable(message);
                trouble = Some(reason.clone());
                vec![Signal::Retrying(reason)]
            }
            Line::TurnCompleted => {
                let text = answer.take().map(Signal::Text);
                text.into_iter().chain([Signal::Finished]).collect()
            }
            Line::TurnFailed { error } => {
                let reason = error
                    .map(|error| readable(error.message))
                    .or_else(|| trouble.take());
                let reason = reason.unwrap_or_else(|| "the agent gave no reason".to_owned());
                vec![Signal::Failed(reason)]
            }
            Line::ItemCompleted { item: Item::Other } | Line::Other => Vec::new(),
        }
    })
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Line {
    #[serde(rename = "item.completed")]
    ItemCompleted { item: Item },
    #[serde(rename = "turn.completed")]
    TurnCompleted,
    #[serde(rename = "turn.failed")]
    TurnFailed { error: Option<Failure> },
    #[serde(rename = "error")]
    Error { message: String },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Item {
    AgentMessage {
        text: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Failure {
    message: String,
}

/// A refusal of the server comes as its JSON body. The sentence for people is inside.
fn readable(message: String) -> String {
    #[derive(Deserialize)]
    struct Body {
        error: Failure,
    }
    serde_json::from_str(&message).map_or(message, |body: Body| body.error.message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AgentKind;
    use crate::drivers::tests::{job, read_all, text};

    #[test]
    fn the_job_ends_the_arguments() {
        assert_eq!(
            invocation(&job(AgentKind::Codex, Some("high"))).arguments[11..],
            [
                "--model",
                "some-model",
                r#"--config=developer_instructions="Be terse.""#,
                r#"--config=model_reasoning_effort="high""#,
            ]
        );
    }

    #[test]
    fn a_setting_keeps_quotes_and_lines() {
        assert_eq!(
            setting("a", "say \"x\"\n\u{7f}"),
            "--config=a=\"say \\\"x\\\"\\n\\u007F\""
        );
    }

    #[test]
    fn the_last_message_is_the_answer() {
        let lines = r#"{"type":"thread.started","thread_id":"1"}
{"type":"turn.started"}
{"type":"item.completed","item":{"id":"item_0","type":"reasoning","text":"hm"}}
{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"I will translate."}}
{"type":"item.completed","item":{"id":"item_2","type":"agent_message","text":"ok"}}
{"type":"turn.completed","usage":{"input_tokens":1}}"#;

        assert_eq!(read_all(reader(), lines), [text("ok"), Signal::Finished]);
    }

    #[test]
    fn a_lost_connection_is_not_the_end() {
        let lines = r#"{"type":"error","message":"Reconnecting... 2/5 (stream disconnected before completion)"}
{"type":"item.completed","item":{"type":"agent_message","text":"ok"}}
{"type":"turn.completed"}"#;

        assert_eq!(
            read_all(reader(), lines),
            [
                Signal::Retrying(
                    "Reconnecting... 2/5 (stream disconnected before completion)".to_owned()
                ),
                text("ok"),
                Signal::Finished,
            ]
        );
    }

    #[test]
    fn the_sentence_in_a_refusal_is_found() {
        let refusal = r#"{"type":"turn.failed","error":{"message":"{\"type\":\"error\",\"status\":400,\"error\":{\"message\":\"The model is not supported.\"}}"}}"#;
        let plain = r#"{"type":"turn.failed","error":{"message":"No luck."}}"#;

        assert_eq!(
            read_all(reader(), refusal),
            [Signal::Failed("The model is not supported.".to_owned())]
        );
        assert_eq!(
            read_all(reader(), plain),
            [Signal::Failed("No luck.".to_owned())]
        );
    }

    #[test]
    fn a_failure_without_a_reason_has_the_last_trouble_as_its_reason() {
        let lines = "{\"type\":\"error\",\"message\":\"offline\"}\n{\"type\":\"turn.failed\"}";

        assert_eq!(
            read_all(reader(), lines),
            [
                Signal::Retrying("offline".to_owned()),
                Signal::Failed("offline".to_owned())
            ]
        );
        assert_eq!(
            read_all(reader(), r#"{"type":"turn.failed"}"#),
            [Signal::Failed("the agent gave no reason".to_owned())]
        );
    }
}
