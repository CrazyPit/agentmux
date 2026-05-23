# agentmux

A small Rust library that wraps the three popular **console AI agents** behind a single streaming API:

- **Claude Code** (`claude`) — Anthropic
- **Codex** (`codex`) — OpenAI
- **Cursor Agent** (`cursor-agent`) — Cursor

Pick an agent, pick a model on that agent, optionally pick a reasoning effort, fire a prompt, receive `Chunk` / `Done` / `Cancelled` / `Error` events on a `Sink` from a background worker thread. Cancellation is one method call away.

The motivating use case is building macOS-side tools that drive a locally-installed agent CLI (rather than calling the cloud API directly) so the user's existing subscription / OAuth login is reused — no API key juggling.

## Install

```toml
[dependencies]
agentmux = { git = "https://github.com/CrazyPit/agentmux" }
```

The library targets macOS but does not currently use any macOS-only APIs; it should compile on Linux too (untested). It assumes the agent binaries are on `$PATH` and that the user is signed in.

## Usage

```rust
use std::sync::{Arc, Mutex};
use agentmux::{AgentKind, Event, Request, Sink, run};

struct CollectSink(Arc<Mutex<String>>);

impl Sink for CollectSink {
    fn emit(&self, event: Event) {
        if let Event::Chunk { text } = event
            && let Ok(mut buf) = self.0.lock()
        {
            buf.push_str(&text);
        }
    }
}

let collected = Arc::new(Mutex::new(String::new()));
let handle = run(
    AgentKind::Claude,
    "haiku".to_owned(),
    Some("low".to_owned()),
    Request {
        system_prompt: "You are a translator. Output only the translation.".to_owned(),
        instruction: "Translate to Russian.".to_owned(),
        source: "Hello".to_owned(),
    },
    Box::new(CollectSink(Arc::clone(&collected))),
);
// To abort: handle.cancel(). Dropping the handle lets the agent finish.
```

## API at a glance

```rust
pub enum AgentKind { Claude, Codex, Cursor }

impl AgentKind {
    pub fn all() -> &'static [AgentKind];
    pub fn id(self) -> &'static str;           // stable "claude"/"codex"/"cursor"
    pub fn display_name(self) -> &'static str; // "Claude" / "Codex" / "Cursor"
    pub fn efforts(self) -> &'static [&'static str];
    pub fn default_effort(self) -> Option<&'static str>;
    pub fn supports_effort(self) -> bool;
    pub fn default_model(self) -> &'static str;
    pub fn models(self) -> Vec<Model>;         // hits the CLI for Cursor — cache!
}

pub struct Model { pub id: String, pub label: String }
pub struct Request { pub system_prompt, pub instruction, pub source: String }
pub enum Event { Chunk { text }, Done, Cancelled, Error { message } }
pub trait Sink: Send + Sync + 'static { fn emit(&self, e: Event); }
pub struct Handle { /* opaque */ }
impl Handle { pub fn cancel(self); }

pub fn run(
    agent: AgentKind,
    model: String,
    effort: Option<String>,
    request: Request,
    sink: Box<dyn Sink>,
) -> Handle;
```

`AgentKind` derives `Serialize`/`Deserialize`/`Default` so it can drop straight into your YAML/JSON config (`claude` | `codex` | `cursor`).

## Per-agent behaviour

| Agent | Model surface | Effort | Streaming |
|---|---|---|---|
| **Claude** | curated: `opus`, `sonnet`, `haiku` | `low` / `medium` / `high` / `xhigh` / `max` | per-token deltas |
| **Codex** | depends on `~/.codex/auth.json` — ChatGPT account only supports `gpt-5.5`; API-key account gets a broader list | `minimal` / `low` / `medium` / `high` | none — whole reply arrives in one `item.completed` event, emitted as a single `Chunk` |
| **Cursor** | live list from `cursor-agent models` (~100 variants — Anthropic, OpenAI, Google, xAI, Moonshot) | none — encoded in model name (`-thinking`, `-high`, `-fast`) | per-token deltas |

## Cold-start tuning

The library already applies the known speedups so a fresh subprocess per prompt finishes about as fast as the CLI allows:

- **Claude**: `--tools '' --disable-slash-commands --strict-mcp-config --mcp-config '{"mcpServers":{}}' --setting-sources user --no-session-persistence` plus env vars `CLAUDE_CODE_DISABLE_CLAUDE_MDS=1`, `CLAUDE_CODE_DISABLE_GIT_INSTRUCTIONS=1`, `CLAUDE_CODE_DISABLE_OFFICIAL_MARKETPLACE_AUTOINSTALL=1`, `CLAUDE_CODE_DISABLE_POLICY_SKILLS=1`. Spawned with `cwd=/tmp` to avoid project-CLAUDE.md auto-discovery. Expect ≈ 3–5 s to first chunk on Haiku.
- **Codex**: `exec --json --ephemeral --ignore-user-config --ignore-rules --skip-git-repo-check -s read-only`. The built-in 22 k-token system prompt cannot be trimmed; floor is ≈ 6 s.
- **Cursor**: `--print --output-format stream-json --stream-partial-output --mode ask --force`. Cursor's ≈ 14 s cold-start is server-side and not currently tunable.

## Auth

The library does not handle auth — it expects each agent CLI to be logged in:

```sh
claude /login         # Anthropic OAuth / API key
codex login           # ChatGPT account or API key
cursor-agent login    # Cursor account
```

For Codex, `~/.codex/auth.json` is read (read-only) to decide which model list to surface. Nothing is written.

## Status

Prototype, version 0.1.0. The API surface is small and unlikely to change radically, but anything is on the table while the only consumer is a single sibling project (Cicero). Pin to a commit SHA if you depend on it.

## Licence

MIT. See [LICENSE](./LICENSE).
