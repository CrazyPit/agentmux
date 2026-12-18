//! What a running agent tells the application.

use serde::Serialize;

/// One step of an answer. As JSON it is `{"type":"chunk","text":"…"}` and so on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// The next piece of the answer.
    Chunk {
        /// It goes right after the pieces before it.
        text: String,
    },
    /// The agent lost its connection or hit a limit and tries again by itself. An agent may do so for
    /// minutes, so a person should see why nothing happens.
    Retrying {
        /// What the agent says about it.
        reason: String,
    },
    /// The answer is complete. Nothing follows.
    Done,
    /// [`Handle::cancel`](crate::Handle::cancel) stopped the answer. Nothing follows.
    Cancelled,
    /// There will be no complete answer. Nothing follows.
    Error {
        /// The reason, for a person.
        message: String,
    },
}

/// Takes the events of one answer. They come one at a time and in order, from a thread of this crate.
///
/// A closure is a sink. It should return quickly: the next piece waits for it.
pub trait Sink: Send + 'static {
    /// Takes the next event.
    fn emit(&self, event: Event);
}

impl<F: Fn(Event) + Send + 'static> Sink for F {
    fn emit(&self, event: Event) {
        self(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_keep_their_json() {
        let json = |event| serde_json::to_string(&event).unwrap();
        assert_eq!(
            json(Event::Chunk {
                text: "hi".to_owned()
            }),
            r#"{"type":"chunk","text":"hi"}"#
        );
        assert_eq!(
            json(Event::Retrying {
                reason: "2/5".to_owned()
            }),
            r#"{"type":"retrying","reason":"2/5"}"#
        );
        assert_eq!(json(Event::Done), r#"{"type":"done"}"#);
        assert_eq!(json(Event::Cancelled), r#"{"type":"cancelled"}"#);
        assert_eq!(
            json(Event::Error {
                message: "no".to_owned()
            }),
            r#"{"type":"error","message":"no"}"#
        );
    }
}
