# Changelog

All notable changes to `agentmux` are recorded here. Format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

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
