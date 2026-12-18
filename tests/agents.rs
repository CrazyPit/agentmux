//! The whole crate against programs that play the agents: real processes, pipes and signals.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use agentmux::{AgentError, AgentKind, Agents, Event, Handle, Job, Prompt};
use tempfile::TempDir;

/// Longer than any of these tests takes on a busy machine.
const LONG: Duration = Duration::from_secs(15);

const PIECE: &str = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"ok"}}}"#;
const END: &str = r#"{"type":"result","subtype":"success","is_error":false,"result":"ok"}"#;

/// A folder with one agent whose program is this shell script.
fn agent(agent: AgentKind, script: &str) -> (TempDir, Agents) {
    let folder = tempfile::tempdir().unwrap();
    let program = folder.path().join(agent.program());
    fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let agents = Agents::in_folders(vec![
        folder.path().to_owned(),
        "/bin".into(),
        "/usr/bin".into(),
    ]);
    (folder, agents)
}

fn ask(agents: &Agents, kind: AgentKind, source: &str) -> (Handle, Receiver<Event>) {
    let job = Job {
        agent: kind,
        model: "a-model".to_owned(),
        effort: None,
        prompt: Prompt {
            system: "Be terse.".to_owned(),
            instruction: "Repeat".to_owned(),
            source: source.to_owned(),
        },
    };
    let (sender, events) = mpsc::channel();
    let handle = agents
        .run(&job, move |event| sender.send(event).unwrap())
        .unwrap();
    (handle, events)
}

/// All events until the sink is gone, which is after the last one.
fn all(events: &Receiver<Event>) -> Vec<Event> {
    let mut seen = Vec::new();
    loop {
        match events.recv_timeout(LONG) {
            Ok(event) => seen.push(event),
            Err(mpsc::RecvTimeoutError::Disconnected) => return seen,
            Err(mpsc::RecvTimeoutError::Timeout) => panic!("no end after {seen:?}"),
        }
    }
}

fn chunk(text: &str) -> Event {
    Event::Chunk {
        text: text.to_owned(),
    }
}

fn error(message: &str) -> Event {
    Event::Error {
        message: message.to_owned(),
    }
}

fn eventually(what: &str, condition: impl Fn() -> bool) {
    let started = Instant::now();
    while !condition() {
        assert!(started.elapsed() < LONG, "still not: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn an_answer_comes_in_pieces_and_ends_once() {
    let (_folder, agents) = agent(
        AgentKind::Claude,
        &format!("cat >/dev/null\necho '{PIECE}'\necho '{PIECE}'\necho '{END}'"),
    );

    let (_handle, events) = ask(&agents, AgentKind::Claude, "x");

    assert_eq!(all(&events), [chunk("ok"), chunk("ok"), Event::Done]);
}

#[test]
fn the_agent_gets_the_prompt_in_an_empty_folder() {
    let (folder, agents) = agent(
        AgentKind::Claude,
        &format!(
            "here=$(dirname \"$0\")\ncat >\"$here/input\"\nls -A >\"$here/files\"\necho '{END}'"
        ),
    );

    let (_handle, events) = ask(&agents, AgentKind::Claude, "Hi");
    all(&events);

    let read = |name: &str| fs::read_to_string(folder.path().join(name)).unwrap();
    assert_eq!(read("input"), "Instruction: Repeat\n\nSource:\nHi");
    assert_eq!(read("files"), "");
}

#[test]
fn the_end_does_not_wait_for_the_program_to_exit() {
    let (folder, agents) = agent(
        AgentKind::Claude,
        &format!(
            "here=$(dirname \"$0\")\necho '{END}'\nwhile [ ! -e \"$here/leave\" ]; do sleep 0.05; done\n: >\"$here/left\""
        ),
    );
    let exists = |name: &str| folder.path().join(name).exists();

    let (_handle, events) = ask(&agents, AgentKind::Claude, "x");

    assert_eq!(events.recv_timeout(LONG), Ok(chunk("ok")));
    assert_eq!(events.recv_timeout(LONG), Ok(Event::Done));
    assert!(!exists("left"));
    fs::write(folder.path().join("leave"), "").unwrap();
    eventually("the program left by itself", || exists("left"));
}

#[test]
fn a_long_text_and_an_agent_that_talks_first_do_not_block_each_other() {
    // More than any pipe holds, in both directions.
    let (_folder, agents) = agent(
        AgentKind::Claude,
        &format!(
            "i=0\nwhile [ $i -lt 3000 ]; do echo '{PIECE}'; i=$((i+1)); done\ncat >/dev/null\necho '{END}'"
        ),
    );

    let (_handle, events) = ask(&agents, AgentKind::Claude, &"x".repeat(2_000_000));
    let events = all(&events);

    assert_eq!(events.len(), 3001);
    assert_eq!(events.last(), Some(&Event::Done));
}

#[test]
fn cancelling_stops_the_agent_and_its_children() {
    let (folder, agents) = agent(
        AgentKind::Claude,
        &format!("sleep 600 &\necho $! >\"$(dirname \"$0\")/child\"\necho '{PIECE}'\nwait"),
    );
    let (handle, events) = ask(&agents, AgentKind::Claude, "x");
    assert_eq!(events.recv_timeout(LONG), Ok(chunk("ok")));

    handle.cancel();
    handle.cancel();

    assert_eq!(all(&events), [Event::Cancelled]);
    let child = fs::read_to_string(folder.path().join("child")).unwrap();
    eventually("the child is gone", || !is_running(child.trim()));
}

fn is_running(process: &str) -> bool {
    let found = std::process::Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", process])
        .output();
    let state = String::from_utf8(found.unwrap().stdout).unwrap();
    !state.trim().is_empty() && !state.starts_with('Z')
}

#[test]
fn cancelling_right_after_the_start_is_not_lost() {
    let (_folder, agents) = agent(AgentKind::Claude, "sleep 600");

    let (handle, events) = ask(&agents, AgentKind::Claude, "x");
    handle.cancel();

    assert_eq!(all(&events), [Event::Cancelled]);
}

#[test]
fn an_answer_that_breaks_off_is_an_error() {
    let (_folder, agents) = agent(AgentKind::Claude, &format!("echo '{PIECE}'"));

    let (_handle, events) = ask(&agents, AgentKind::Claude, "x");

    assert_eq!(
        all(&events),
        [
            chunk("ok"),
            error("the agent stopped in the middle of its answer")
        ]
    );
}

#[test]
fn the_reason_on_the_standard_error_is_told() {
    let (_folder, agents) = agent(AgentKind::Cursor, "echo 'Error: not signed in' >&2\nexit 1");

    let (_handle, events) = ask(&agents, AgentKind::Cursor, "x");

    assert_eq!(all(&events), [error("Error: not signed in")]);
}

#[test]
fn codex_goes_on_after_a_lost_connection() {
    let (_folder, agents) = agent(
        AgentKind::Codex,
        r#"cat >/dev/null
echo '{"type":"error","message":"Reconnecting... 2/5"}'
echo '{"type":"item.completed","item":{"type":"agent_message","text":"ok"}}'
echo '{"type":"turn.completed"}'"#,
    );

    let (_handle, events) = ask(&agents, AgentKind::Codex, "x");

    let retrying = Event::Retrying {
        reason: "Reconnecting... 2/5".to_owned(),
    };
    assert_eq!(all(&events), [retrying, chunk("ok"), Event::Done]);
}

#[test]
fn a_missing_agent_is_named() {
    let agents = Agents::in_folders(vec![]);

    assert!(!agents.is_installed(AgentKind::Cursor));
    assert_eq!(
        agents.models(AgentKind::Cursor).unwrap_err().to_string(),
        "Cursor is not installed: there is no program `cursor-agent`"
    );
}

#[test]
fn models_come_from_the_agent() {
    let (_folder, agents) = agent(
        AgentKind::Cursor,
        "[ \"$1\" = models ] && echo 'auto - Auto (default)'",
    );

    let models = agents.models(AgentKind::Cursor).unwrap();

    assert!(agents.is_installed(AgentKind::Cursor));
    assert_eq!(models.len(), 1);
    assert_eq!(
        (models[0].id.as_str(), models[0].label.as_str()),
        ("auto", "Auto")
    );
}

#[test]
fn claude_has_its_aliases_and_the_best_is_first() {
    let (_folder, agents) = agent(AgentKind::Claude, "");

    let models = agents.models(AgentKind::Claude).unwrap();

    let ids: Vec<_> = models.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(ids, ["opus", "sonnet", "haiku", "fable"]);
    assert_eq!(models[0].efforts, ["low", "medium", "high", "xhigh", "max"]);
    assert_eq!(models[0].default_effort.as_deref(), Some("medium"));
}

#[test]
fn an_agent_that_does_not_end_by_itself_is_ended() {
    let (folder, agents) = agent(
        AgentKind::Claude,
        &format!("echo $$ >\"$(dirname \"$0\")/number\"\necho '{END}'\nexec sleep 600"),
    );

    let (_handle, events) = ask(&agents, AgentKind::Claude, "x");

    assert_eq!(all(&events), [chunk("ok"), Event::Done]);
    let number = fs::read_to_string(folder.path().join("number")).unwrap();
    eventually("the agent is gone", || !is_running(number.trim()));
}

#[test]
fn an_agent_without_models_says_why() {
    let (_folder, agents) = agent(AgentKind::Cursor, "echo 'no network' >&2\nexit 1");

    let error = agents.models(AgentKind::Cursor).unwrap_err();

    assert!(matches!(&error, AgentError::NoModels { reason, .. } if reason == "no network"));
    assert_eq!(
        error.to_string(),
        "Cursor lists no models: no network. Signed out? Run `cursor-agent login`"
    );
}

#[test]
fn an_agent_that_is_signed_out_says_so() {
    let (_folder, agents) = agent(
        AgentKind::Grok,
        "echo 'You are not authenticated.'\necho 'Available models:'\necho '  * default (default)'",
    );

    assert_eq!(
        agents.models(AgentKind::Grok).unwrap_err().to_string(),
        "Grok lists no models: You are not authenticated. Signed out? Run `grok login`"
    );
}

#[test]
fn the_folder_agents_run_in_stays_empty() {
    let folder = std::env::temp_dir().join("agentmux");
    let (_folder, agents) = agent(AgentKind::Claude, &format!("echo '{END}'"));

    let (_handle, events) = ask(&agents, AgentKind::Claude, "x");
    all(&events);

    assert_eq!(fs::read_dir(Path::new(&folder)).unwrap().count(), 0);
}
