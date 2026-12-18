//! Cursor Agent: `cursor-agent --print`.
//!
//! Every piece of text comes twice: first by itself, then once more in a message with everything since
//! the last such message. Those repetitions must be told from the pieces, or the answer doubles:
//!
//! - before a tool call, the repetition has a `model_call_id`;
//! - at the end, it has no `timestamp_ms`;
//! - before a retry or a question, it looks like any piece. Only the line after it tells.

use serde::Deserialize;

use super::{Invocation, Reader, Signal, owned};
use crate::Job;

const ARGUMENTS: [&str; 7] = [
    "--print",
    "--output-format=stream-json",
    "--stream-partial-output",
    // Questions and answers: files are only read.
    "--mode=ask",
    "--sandbox=enabled",
    // The folder is ours and empty. Without this the agent asks, and nobody answers.
    "--trust",
    "--model",
];

pub(super) fn invocation(job: &Job) -> Invocation {
    let mut arguments = owned(&ARGUMENTS);
    arguments.push(job.model.clone());
    Invocation {
        arguments,
        environment: &[],
        input: job.prompt.message_with_rules(),
        reader: reader(),
    }
}

fn reader() -> Reader {
    let mut pieces = Pieces::default();
    Box::new(move |line| {
        serde_json::from_str(line).map_or_else(|_not_for_us| Vec::new(), |line| pieces.read(line))
    })
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Line {
    Assistant {
        message: Message,
        timestamp_ms: Option<u64>,
        model_call_id: Option<String>,
    },
    Retry,
    InteractionQuery,
    Result {
        #[serde(default)]
        is_error: bool,
        #[serde(default)]
        result: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Message {
    content: Vec<Content>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Content {
    Text {
        text: String,
    },
    #[serde(other)]
    Other,
}

/// What was said so far, as far as it is needed to know a repetition.
#[derive(Default)]
struct Pieces {
    /// All text since the last repetition.
    since_repetition: String,
    /// A piece equal to all of that. It waits for the next line to tell what it is.
    doubtful: Option<String>,
    said_something: bool,
}

impl Pieces {
    fn read(&mut self, line: Line) -> Vec<Signal> {
        match line {
            Line::Assistant {
                message,
                timestamp_ms,
                model_call_id,
            } => {
                let text = message.text();
                if text.is_empty() {
                    return Vec::new();
                }
                let is_piece = timestamp_ms.is_some() && model_call_id.is_none();
                if is_piece {
                    self.piece(text)
                } else {
                    self.repetition(text)
                }
            }
            Line::Retry => {
                self.forget();
                vec![Signal::Retrying("Cursor lost its connection".to_owned())]
            }
            Line::InteractionQuery => {
                self.forget();
                Vec::new()
            }
            Line::Result {
                is_error: true,
                result,
            } => vec![Signal::Failed(result)],
            Line::Result { result, .. } => {
                let mut signals = self.settle();
                if !self.said_something && !result.is_empty() {
                    signals.push(Signal::Text(result));
                }
                signals.push(Signal::Finished);
                signals
            }
            Line::Other => Vec::new(),
        }
    }

    fn piece(&mut self, text: String) -> Vec<Signal> {
        let mut signals = self.settle();
        if text == self.since_repetition {
            self.doubtful = Some(text);
        } else {
            signals.push(self.say(text));
        }
        signals
    }

    /// Text that was said already, unless it came without any pieces.
    fn repetition(&mut self, text: String) -> Vec<Signal> {
        let mut signals = self.settle();
        if self.since_repetition.is_empty() && !self.said_something {
            signals.push(self.say(text));
        }
        self.since_repetition.clear();
        signals
    }

    /// The doubtful piece was a piece: no line that follows a repetition came after it.
    fn settle(&mut self) -> Vec<Signal> {
        let doubtful = self.doubtful.take();
        doubtful.map(|text| self.say(text)).into_iter().collect()
    }

    /// The doubtful piece was a repetition.
    fn forget(&mut self) {
        self.doubtful = None;
        self.since_repetition.clear();
    }

    fn say(&mut self, text: String) -> Signal {
        self.since_repetition.push_str(&text);
        self.said_something = true;
        Signal::Text(text)
    }
}

impl Message {
    fn text(self) -> String {
        let texts = self
            .content
            .into_iter()
            .filter_map(|content| match content {
                Content::Text { text } => Some(text),
                Content::Other => None,
            });
        texts.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AgentKind;
    use crate::drivers::tests::{job, read_all, text};

    const END: &str = r#"{"type":"result","subtype":"success","is_error":false,"result":"whole"}"#;

    fn piece(text: &str) -> String {
        said(text, r#","timestamp_ms":1"#)
    }

    fn said(text: &str, rest: &str) -> String {
        format!(
            r#"{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"text","text":"{text}"}}]}}{rest}}}"#
        )
    }

    fn read(lines: &[String]) -> Vec<Signal> {
        read_all(reader(), &lines.join("\n"))
    }

    #[test]
    fn the_rules_stand_before_the_instruction() {
        let invocation = invocation(&job(AgentKind::Cursor, Some("high")));

        assert_eq!(invocation.arguments[6..], ["--model", "some-model"]);
        assert!(
            invocation
                .input
                .starts_with("Be terse.\n\n---\n\nInstruction: Translate")
        );
    }

    #[test]
    fn the_message_at_the_end_is_a_repetition() {
        let lines = [piece("a"), piece("b"), said("ab", ""), END.to_owned()];

        assert_eq!(read(&lines), [text("a"), text("b"), Signal::Finished]);
    }

    #[test]
    fn the_message_before_a_tool_call_is_a_repetition() {
        let before_call = said("ab", r#","timestamp_ms":1,"model_call_id":"1""#);
        let lines = [
            piece("a"),
            piece("b"),
            before_call,
            piece("c"),
            said("c", ""),
            END.to_owned(),
        ];

        assert_eq!(
            read(&lines),
            [text("a"), text("b"), text("c"), Signal::Finished]
        );
    }

    #[test]
    fn a_repetition_that_comes_twice_is_said_once() {
        let before_call = said("ab", r#","timestamp_ms":1,"model_call_id":"1""#);
        let lines = [piece("ab"), before_call, said("ab", ""), END.to_owned()];

        assert_eq!(read(&lines), [text("ab"), Signal::Finished]);
    }

    #[test]
    fn the_message_before_a_retry_is_a_repetition() {
        let retry = r#"{"type":"retry","subtype":"starting","timestamp_ms":1}"#.to_owned();
        let lines = [piece("a"), piece("a"), retry, piece("b"), END.to_owned()];

        assert_eq!(
            read(&lines),
            [
                text("a"),
                Signal::Retrying("Cursor lost its connection".to_owned()),
                text("b"),
                Signal::Finished,
            ]
        );
    }

    #[test]
    fn a_word_said_twice_is_not_a_repetition() {
        let lines = [
            piece("ha"),
            piece("ha"),
            piece("!"),
            said("haha!", ""),
            END.to_owned(),
        ];

        assert_eq!(
            read(&lines),
            [text("ha"), text("ha"), text("!"), Signal::Finished]
        );
        assert_eq!(
            read(&[piece("ha"), piece("ha"), END.to_owned()]),
            [text("ha"), text("ha"), Signal::Finished]
        );
    }

    #[test]
    fn an_answer_without_pieces_is_not_lost() {
        assert_eq!(
            read(&[said("ab", ""), END.to_owned()]),
            [text("ab"), Signal::Finished]
        );
        assert_eq!(read(&[END.to_owned()]), [text("whole"), Signal::Finished]);
    }

    #[test]
    fn a_failure_has_its_reason() {
        let line = r#"{"type":"result","is_error":true,"result":"no plan"}"#.to_owned();

        assert_eq!(read(&[line]), [Signal::Failed("no plan".to_owned())]);
    }
}
