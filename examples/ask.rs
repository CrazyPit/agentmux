//! Asks a real agent one short question: `cargo run --example ask -- claude haiku`.
//!
//! The tests use fake agents. This shows that the real one still takes our arguments and that we still
//! understand its output. Without a model it lists the agents and their models.

use std::io::{self, Write as _};
use std::sync::mpsc;
use std::time::Instant;

use agentmux::{AgentKind, Agents, Event, Job, Prompt};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let agent: AgentKind = arguments.next().unwrap_or_default().parse()?;
    let agents = Agents::discover();
    let mut out = io::stdout();
    let Some(model) = arguments.next() else {
        for model in agents.models(agent)? {
            writeln!(out, "{} — {} {:?}", model.id, model.label, model.efforts)?;
        }
        return Ok(());
    };
    let job = Job {
        agent,
        model,
        effort: arguments.next(),
        prompt: Prompt {
            system: "You transform text. Output only the result.".to_owned(),
            instruction: "Translate to Russian.".to_owned(),
            source: "Good morning! How are you today?".to_owned(),
        },
    };
    let started = Instant::now();
    let (sender, events) = mpsc::channel();
    let _handle = agents.run(&job, move |event| {
        let _gone = sender.send(event);
    })?;
    for event in events {
        writeln!(out, "{:>6} ms  {event:?}", started.elapsed().as_millis())?;
        if matches!(event, Event::Error { .. }) {
            return Err("no answer".into());
        }
    }
    Ok(())
}
