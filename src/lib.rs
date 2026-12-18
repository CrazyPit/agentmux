//! One streaming API over the console agents people already have: Claude Code, OpenAI Codex, Cursor
//! Agent and Grok Build.
//!
//! An application names an agent, a model and a prompt, and gets the answer piece by piece. The
//! agent's own program does the talking, so the user's subscription and sign-in are used and no API
//! key is needed. Each agent has its own arguments and its own JSON; that stays in here.
//!
//! - in: a [`Job`];
//! - out: [`Event`]s into a [`Sink`], the last of which is always [`Event::Done`],
//!   [`Event::Cancelled`] or [`Event::Error`];
//! - not here: signing in, retries of our own, and anything an agent does with files. An agent is
//!   started without tools, in an empty folder, because it is only asked to write text.
//!
//! ```no_run
//! use agentmux::{AgentKind, Agents, Event, Job, Prompt};
//!
//! let agents = Agents::discover();
//! let job = Job {
//!     agent: AgentKind::Claude,
//!     model: "haiku".to_owned(),
//!     effort: Some("low".to_owned()),
//!     prompt: Prompt {
//!         system: "You are a translator. Output only the translation.".to_owned(),
//!         instruction: "Translate to Russian.".to_owned(),
//!         source: "Hello".to_owned(),
//!     },
//! };
//! let (sender, events) = std::sync::mpsc::channel();
//! let handle = agents.run(&job, move |event| {
//!     // Nobody listens any more: the answer is not needed.
//!     let _gone = sender.send(event);
//! })?;
//! for event in events {
//!     if let Event::Chunk { text } = event {
//!         // Show it. `handle.cancel()` stops the agent.
//!     }
//! }
//! # Ok::<(), agentmux::AgentError>(())
//! ```

mod agent;
mod agents;
mod catalogue;
mod drivers;
mod event;
mod folders;
mod job;
mod worker;

pub use agent::{AgentKind, UnknownAgent};
pub use agents::{AgentError, Agents};
pub use catalogue::Model;
pub use event::{Event, Sink};
pub use job::{Job, Prompt};
pub use worker::Handle;
