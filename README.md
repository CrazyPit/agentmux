# agentmux

One streaming API over the console agents you already have:

| Agent | Program | Models | Effort | The answer comes |
|---|---|---|---|---|
| Claude Code | `claude` | short names: `opus`, `sonnet`, `haiku`, `fable` — always the newest | `low` … `max` | in pieces |
| OpenAI Codex | `codex` | asked from `codex debug models` | asked, per model | whole |
| Cursor Agent | `cursor-agent` | asked from `cursor-agent models` | a part of the model's name | in pieces |
| Grok Build | `grok` | asked from `grok models` | `low`, `medium`, `high` | in pieces |

The agent's own program does the talking. So your subscription and sign-in are used, and no API key is
needed. It is meant for programs that want text from a model, such as a translator on a hotkey. An agent
gets no tools and runs in an empty folder.

## Use

```toml
[dependencies]
agentmux = { git = "https://github.com/CrazyPit/agentmux", rev = "…" }
```

```rust
use agentmux::{AgentKind, Agents, Event, Job, Prompt};

let agents = Agents::discover();
let models = agents.models(AgentKind::Codex)?; // asks the program: keep the answer
let job = Job {
    agent: AgentKind::Codex,
    model: models[0].id.clone(),
    effort: models[0].default_effort.clone(),
    prompt: Prompt {
        system: "You are a translator. Output only the translation.".to_owned(),
        instruction: "Translate to Russian.".to_owned(),
        source: "Hello".to_owned(),
    },
};
let handle = agents.run(&job, |event| match event {
    Event::Chunk { text } => print!("{text}"),
    Event::Retrying { reason } => eprintln!("still trying: {reason}"),
    Event::Done => println!(),
    Event::Cancelled => {}
    Event::Error { message } => eprintln!("{message}"),
})?;
// handle.cancel() stops the agent and everything it started.
```

The sink gets any number of `Chunk` and `Retrying`, then exactly one of `Done`, `Cancelled` and `Error`.

An agent is a program of its own and outlives yours. Call `cancel` before you exit.

To test your application without a sign-in, give `Agents::in_folders` a folder with scripts that play the
agents. [tests/agents.rs](tests/agents.rs) does that.

## Sign in

Once, in a terminal: `claude auth login`, `codex login`, `cursor-agent login`, `grok login`.

## Speed

Most of the time goes into the start of the agent. Every run already leaves out plugins, hooks, project
instructions, MCP servers and saved sessions. With Claude Code 2.1.352, `--safe-mode` brought the first
piece after 3.0–3.3 s instead of 4.6–5.8 s, and the end is told as soon as the agent says it, about 0.8 s
before the program is gone.

## Develop

`just setup` once, then `just check`. The rules are in [AGENTS.md](AGENTS.md).

## Licence

MIT. See [LICENSE](LICENSE).
