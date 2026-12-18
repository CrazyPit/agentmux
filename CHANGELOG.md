# Changelog

All notable changes to `agentmux` are recorded here. Format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [0.2.0] — unreleased

### Added

- **Grok Build** (`grok`) as the fourth agent.
- `Agents`: finds the programs, also in the folders that are missing from the `PATH` of an application
  started from the Dock. `Agents::in_folders` takes scripts that play the agents, for tests.
- `Event::Retrying`: the agent has trouble and goes on trying.
- `Model::efforts` and `Model::default_effort`. Codex has different levels for different models.

### Changed

- **The way in is `Agents::run(&job, sink)`.** It returns an error when the program is missing. A closure
  is a sink.
- Codex's models come from `codex debug models` instead of a list in the code that knew `gpt-5.5` only.
- Claude Code runs with `--safe-mode`: no plugins and hooks of the user, and an earlier first piece.
- The system prompt of Codex goes into `developer_instructions`, apart from the user's text.
- `Done` comes when the agent says it is done, not when its program is gone.
- An answer that breaks off is an `Error`. It was `Done` when the program ended without complaint.

### Removed

- `AgentKind::models`, `efforts`, `default_effort`, `supports_effort` and `default_model`. They belong to
  the models now, and the first model of the list is the one to start with.

### Fixed

- Codex's effort had no effect: the setting was called `reasoning_effort`, which Codex does not know.
- The first lost connection of Codex ended the answer, although Codex goes on by itself.
- Cancelling right after the start was lost, and the agent went on in the background.
- Cancelling left the children of the agent running, and a zombie process.
- A long text could block for ever when the agent talked before it had read everything.
- The reason of a failure was lost: `exited with status 1` instead of what the agent said.
- Cursor's text could come twice around tool calls and retries.

### Security

- Cursor ran with `--force`, which approves every command the model asks for, on a text that a stranger
  may have written. It now runs in its sandbox and without that flag.
- The system prompt went into the log with the arguments.

## [0.1.0] — 2026-05-23

### Added

- Initial extraction from the [Cicero](https://github.com/CrazyPit/cicero)
  prototype into a standalone library crate.
- `AgentKind` enum (Claude / Codex / Cursor) with stable id, display
  name, effort list, default model, and a `models()` accessor that
  resolves the live model list per agent.
- `Request` / `Event` / `Sink` / `Handle` types and a single
  `run(agent, model, effort, request, sink)` entry point that streams
  events from a background worker thread.
- Per-agent subprocess driver applying every documented cold-start
  speedup: `--tools '' --strict-mcp-config --setting-sources user`
  plus `CLAUDE_CODE_DISABLE_*` env vars for Claude; `--ignore-user-config
  --ignore-rules --ephemeral` for Codex; `--mode ask --force` for
  Cursor; `cwd=/tmp` for all three to avoid project-context walking.
- Cursor model list fetched live via `cursor-agent models` (ANSI
  escapes stripped).
- Codex auth-mode detection from `~/.codex/auth.json` so the model
  picker surfaces only ids the backend will accept (only `gpt-5.5` on
  a ChatGPT-subscription account).
- Structured `ParseOutcome::Error` propagation: Codex's
  `{"type":"error","message":"…"}` events are unwrapped and surfaced as
  `Event::Error` carrying the upstream message.
- Cursor stream parser distinguishing per-token chunks (`timestamp_ms`
  present) from the final consolidation event (no `timestamp_ms`).
