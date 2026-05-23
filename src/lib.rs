//! `agentmux` — unified streaming API over the three console agent CLIs.
//!
//! Many local AI workflows boil down to: pick an agent (Anthropic's
//! `claude`, `OpenAI`'s `codex`, Cursor's `cursor-agent`), pick a model on
//! that agent, optionally pick a reasoning effort, send a prompt, stream
//! the response back. This crate hides the per-agent argv/stdin/JSONL
//! quirks behind a small facade so applications driving headless agents
//! can swap between them without re-implementing the same plumbing.
//!
//! # Example
//!
//! ```no_run
//! use std::sync::{Arc, Mutex};
//! use agentmux::{AgentKind, Event, Request, Sink, run};
//!
//! struct CollectSink(Arc<Mutex<String>>);
//! impl Sink for CollectSink {
//!     fn emit(&self, event: Event) {
//!         if let Event::Chunk { text } = event
//!             && let Ok(mut buf) = self.0.lock()
//!         {
//!             buf.push_str(&text);
//!         }
//!     }
//! }
//!
//! let collected = Arc::new(Mutex::new(String::new()));
//! let handle = run(
//!     AgentKind::Claude,
//!     "haiku".to_owned(),
//!     Some("low".to_owned()),
//!     Request {
//!         system_prompt: "You are a translator. Output only the translation.".to_owned(),
//!         instruction: "Translate to Russian.".to_owned(),
//!         source: "Hello".to_owned(),
//!     },
//!     Box::new(CollectSink(Arc::clone(&collected))),
//! );
//! // Optional: `handle.cancel()` to abort.
//! drop(handle);
//! ```

mod claude;
mod codex;
mod cursor;
mod process;

use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};

/// Which console agent to drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    /// Anthropic Claude Code (`claude` binary).
    #[default]
    Claude,
    /// `OpenAI` Codex (`codex` binary).
    Codex,
    /// Cursor agent (`cursor-agent` binary).
    Cursor,
}

impl AgentKind {
    /// All known agents, in stable display order.
    #[must_use]
    pub fn all() -> &'static [AgentKind] {
        &[AgentKind::Claude, AgentKind::Codex, AgentKind::Cursor]
    }

    /// Stable lower-case identifier (`"claude"`, `"codex"`, `"cursor"`).
    /// Used as the YAML/JSON serialised form.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            AgentKind::Claude => "claude",
            AgentKind::Codex => "codex",
            AgentKind::Cursor => "cursor",
        }
    }

    /// Human-readable label suitable for UI pickers.
    #[must_use]
    pub fn display_name(self) -> &'static str {
        match self {
            AgentKind::Claude => "Claude",
            AgentKind::Codex => "Codex",
            AgentKind::Cursor => "Cursor",
        }
    }

    /// Effort / reasoning levels accepted by this agent. Empty if the
    /// agent has no effort concept (Cursor encodes it in the model name
    /// instead).
    #[must_use]
    pub fn efforts(self) -> &'static [&'static str] {
        match self {
            AgentKind::Claude => &["low", "medium", "high", "xhigh", "max"],
            AgentKind::Codex => &["minimal", "low", "medium", "high"],
            AgentKind::Cursor => &[],
        }
    }

    /// Default effort, or `None` if the agent has no effort concept.
    #[must_use]
    pub fn default_effort(self) -> Option<&'static str> {
        match self {
            AgentKind::Claude | AgentKind::Codex => Some("medium"),
            AgentKind::Cursor => None,
        }
    }

    /// Whether this agent accepts an effort parameter at all.
    #[must_use]
    pub fn supports_effort(self) -> bool {
        !self.efforts().is_empty()
    }

    /// Stable default model identifier for the agent. Useful as a
    /// fallback when no user choice has been recorded.
    #[must_use]
    pub fn default_model(self) -> &'static str {
        match self {
            AgentKind::Claude => "opus",
            AgentKind::Codex => "gpt-5.5",
            AgentKind::Cursor => "auto",
        }
    }

    /// Resolve the live list of models available for this agent.
    ///
    /// For Claude this returns the small curated list of public aliases
    /// (`opus`, `sonnet`, `haiku`). For Codex the list depends on the
    /// auth mode found in `~/.codex/auth.json`: a `ChatGPT`-subscription
    /// account currently only accepts `gpt-5.5`; an API-key account
    /// gets a broader curated list. For Cursor the list is fetched live
    /// via `cursor-agent models` — that subprocess call takes ~1–2 s,
    /// so cache the result if you are calling this on every paint.
    #[must_use]
    pub fn models(self) -> Vec<Model> {
        match self {
            AgentKind::Claude => claude::models(),
            AgentKind::Codex => codex::models(),
            AgentKind::Cursor => cursor::models(),
        }
    }
}

/// A model entry — `id` is what the agent CLI expects on the wire,
/// `label` is the human-readable name. For Claude and Codex the two are
/// usually identical (`opus`, `gpt-5.5`); for Cursor the distinction
/// matters (id `claude-4.5-sonnet`, label `Sonnet 4.5`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Model {
    /// Identifier passed to the CLI's `--model` flag.
    pub id: String,
    /// Display label for UI pickers.
    pub label: String,
}

impl Model {
    /// Construct a [`Model`] where the id is also the label.
    #[must_use]
    pub fn from_id(id: impl Into<String>) -> Self {
        let id = id.into();
        let label = id.clone();
        Self { id, label }
    }
}

/// A single request to an agent.
#[derive(Debug, Clone)]
pub struct Request {
    /// System prompt sent ahead of the user message. For agents that
    /// have no `--system-prompt` CLI flag (Codex, Cursor) this is
    /// prepended to the user message instead.
    pub system_prompt: String,
    /// Free-form instruction from the user. Combined with `source`
    /// when building the on-the-wire user message.
    pub instruction: String,
    /// Source text the instruction applies to. May be empty.
    pub source: String,
}

/// Events streamed from the agent.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// A piece of assistant text — append to the in-progress output.
    Chunk {
        /// Fragment of assistant text.
        text: String,
    },
    /// The generation completed normally.
    Done,
    /// The generation was cancelled (either via [`Handle::cancel`] or
    /// because another `run` superseded it on the same handle).
    Cancelled,
    /// The agent reported a structured error or its subprocess failed.
    Error {
        /// Human-readable error message — surface this to the user.
        message: String,
    },
}

/// Receiver of [`Event`]s emitted by a running agent.
///
/// Implementations are typically thin wrappers that bridge to whatever
/// the embedding application uses for cross-thread notification
/// (channels, framework events, signals). The library guarantees that
/// `emit` calls for a single `run` are serialised (one worker thread
/// per generation).
pub trait Sink: Send + Sync + 'static {
    /// Deliver one event. Should be cheap and non-blocking.
    fn emit(&self, event: Event);
}

/// Handle returned by [`run`]; calling [`Handle::cancel`] aborts the
/// underlying subprocess. Dropping the handle without cancelling lets
/// the agent finish on its own.
pub struct Handle {
    cancel: Arc<Mutex<Option<CancelFn>>>,
}

type CancelFn = Box<dyn FnOnce() + Send>;

impl Handle {
    pub(crate) fn new(cancel: CancelFn) -> Self {
        Self {
            cancel: Arc::new(Mutex::new(Some(cancel))),
        }
    }

    /// Abort the underlying generation, if it is still running.
    /// Idempotent — calling twice does nothing the second time. The
    /// worker thread still emits an [`Event::Cancelled`] before exiting.
    pub fn cancel(self) {
        let mut guard = self
            .cancel
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(f) = guard.take() {
            f();
        }
    }
}

/// Submit `request` to `agent` using `model` and `effort`. Streams
/// [`Event`]s into `sink` from a background worker thread. Returns
/// immediately with a [`Handle`] the caller can use to cancel the
/// generation.
///
/// `effort` is ignored for agents that do not support an effort flag
/// (Cursor encodes the same idea as a model-name suffix). Pass the
/// raw model `id` from [`AgentKind::models`]; passing an id the agent
/// does not recognise surfaces as an [`Event::Error`] from the agent
/// itself.
#[must_use]
pub fn run(
    agent: AgentKind,
    model: String,
    effort: Option<String>,
    request: Request,
    sink: Box<dyn Sink>,
) -> Handle {
    match agent {
        AgentKind::Claude => claude::run(
            model,
            effort.unwrap_or_else(|| "medium".to_owned()),
            request,
            sink,
        ),
        AgentKind::Codex => codex::run(
            model,
            effort.unwrap_or_else(|| "medium".to_owned()),
            request,
            sink,
        ),
        AgentKind::Cursor => cursor::run(model, request, sink),
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn agent_kind_id_is_stable_lowercase() {
        assert_eq!(AgentKind::Claude.id(), "claude");
        assert_eq!(AgentKind::Codex.id(), "codex");
        assert_eq!(AgentKind::Cursor.id(), "cursor");
    }

    #[test]
    fn agent_kind_round_trips_through_json() {
        for a in AgentKind::all() {
            let s = serde_json::to_string(a).unwrap();
            let back: AgentKind = serde_json::from_str(&s).unwrap();
            assert_eq!(*a, back);
        }
    }

    #[test]
    fn supports_effort_matches_efforts_list() {
        for a in AgentKind::all() {
            assert_eq!(a.supports_effort(), !a.efforts().is_empty());
            assert_eq!(a.default_effort().is_some(), a.supports_effort());
        }
    }

    #[test]
    fn model_from_id_dups_label() {
        let m = Model::from_id("opus");
        assert_eq!(m.id, "opus");
        assert_eq!(m.label, "opus");
    }

    #[test]
    fn event_chunk_serialises_with_internal_tag() {
        let e = Event::Chunk {
            text: "hi".to_owned(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert_eq!(json, r#"{"type":"chunk","text":"hi"}"#);
    }

    #[test]
    fn event_done_serialises_with_only_tag() {
        let json = serde_json::to_string(&Event::Done).unwrap();
        assert_eq!(json, r#"{"type":"done"}"#);
    }
}
