//! The stream Claude Code and Grok Build share: the events of Anthropic's Messages API, a `result` at
//! the end, and `system` lines in between.

use serde::Deserialize;

use super::{Reader, Signal};

/// Reads such a stream.
pub(super) fn reader() -> Reader {
    let mut answer = Answer::default();
    Box::new(move |line| {
        serde_json::from_str(line).map_or_else(|_not_for_us| Vec::new(), |line| answer.read(line))
    })
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Line {
    StreamEvent {
        event: StreamEvent,
    },
    System {
        #[serde(default)]
        subtype: String,
        #[serde(default)]
        attempt: u64,
        #[serde(default)]
        max_retries: u64,
        /// The kind of trouble, such as `rate_limit` or `overloaded`.
        error: Option<String>,
    },
    Result(Outcome),
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum StreamEvent {
    ContentBlockDelta {
        delta: Delta,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Delta {
    TextDelta {
        text: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Outcome {
    #[serde(default)]
    is_error: bool,
    /// The whole answer, or the reason when `is_error` is set.
    result: Option<String>,
    #[serde(default)]
    errors: Vec<String>,
    stop_reason: Option<String>,
}

/// The answer so far.
#[derive(Default)]
struct Answer {
    said_something: bool,
}

impl Answer {
    fn read(&mut self, line: Line) -> Vec<Signal> {
        match line {
            Line::StreamEvent {
                event:
                    StreamEvent::ContentBlockDelta {
                        delta: Delta::TextDelta { text },
                    },
            } => {
                self.said_something = true;
                vec![Signal::Text(text)]
            }
            Line::System {
                subtype,
                attempt,
                max_retries,
                error,
            } if subtype == "api_retry" => {
                let error = error.unwrap_or_else(|| "no connection".to_owned());
                vec![Signal::Retrying(format!(
                    "{error}, try {attempt} of {max_retries}"
                ))]
            }
            Line::Result(outcome) => self.end(outcome),
            Line::StreamEvent { .. } | Line::System { .. } | Line::Other => Vec::new(),
        }
    }

    /// `is_error` decides. The `subtype` next to it can say `success` on a failure.
    fn end(&self, outcome: Outcome) -> Vec<Signal> {
        let result = outcome.result.filter(|result| !result.is_empty());
        if outcome.is_error {
            let reason = result.or_else(|| outcome.errors.into_iter().next());
            return failed(&reason.unwrap_or_else(|| "the agent gave no reason".to_owned()));
        }
        match outcome.stop_reason.as_deref() {
            Some("refusal") => failed("the model declined to answer"),
            Some("max_tokens") => failed("the answer was cut off: it is too long for the model"),
            _ => {
                // An answer that did not come in pieces is only here.
                let whole = result.filter(|_result| !self.said_something);
                whole
                    .map(Signal::Text)
                    .into_iter()
                    .chain([Signal::Finished])
                    .collect()
            }
        }
    }
}

fn failed(reason: &str) -> Vec<Signal> {
    vec![Signal::Failed(reason.to_owned())]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::tests::{read_all, text};

    #[test]
    fn the_pieces_of_text_are_the_answer() {
        let lines = r#"{"type":"system","subtype":"init","tools":[]}
{"type":"stream_event","event":{"type":"message_start","message":{}}}
{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"hm"}}}
{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"o"}}}
{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"k"}}}
{"type":"assistant","message":{"content":[{"type":"text","text":"ok"}]}}
{"type":"result","subtype":"success","is_error":false,"result":"ok","stop_reason":"end_turn"}"#;

        assert_eq!(
            read_all(reader(), lines),
            [text("o"), text("k"), Signal::Finished]
        );
    }

    #[test]
    fn an_answer_that_came_in_one_piece_is_not_lost() {
        let line = r#"{"type":"result","is_error":false,"result":"ok"}"#;

        assert_eq!(read_all(reader(), line), [text("ok"), Signal::Finished]);
    }

    #[test]
    fn a_failure_called_success_is_a_failure() {
        let lines = r#"{"type":"result","subtype":"success","is_error":true,"result":"There's an issue with the selected model (nope-1)."}
{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["Not signed in."]}
{"type":"result","is_error":true}"#;

        assert_eq!(
            read_all(reader(), lines),
            [
                Signal::Failed("There's an issue with the selected model (nope-1).".to_owned()),
                Signal::Failed("Not signed in.".to_owned()),
                Signal::Failed("the agent gave no reason".to_owned()),
            ]
        );
    }

    #[test]
    fn an_incomplete_answer_is_a_failure() {
        let outcome =
            |stop| format!(r#"{{"type":"result","is_error":false,"stop_reason":"{stop}"}}"#);

        assert_eq!(
            read_all(reader(), &outcome("refusal")),
            [Signal::Failed("the model declined to answer".to_owned())]
        );
        assert_eq!(
            read_all(reader(), &outcome("max_tokens")),
            [Signal::Failed(
                "the answer was cut off: it is too long for the model".to_owned()
            )]
        );
    }

    #[test]
    fn a_retry_is_told() {
        let line = r#"{"type":"system","subtype":"api_retry","attempt":2,"max_retries":10,"error":"overloaded"}"#;

        assert_eq!(
            read_all(reader(), line),
            [Signal::Retrying("overloaded, try 2 of 10".to_owned())]
        );
    }
}
