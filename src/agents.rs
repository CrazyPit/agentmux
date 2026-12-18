//! The way in: which agents are here, what models they have, and asking one.

use std::io;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use crate::catalogue::Source;
use crate::worker::{self, Handle};
use crate::{AgentKind, Job, Model, Sink, catalogue, drivers, folders};

/// How long an agent may take to list its models. Cursor asks its server, which takes seconds.
const LISTING_TIME: Duration = Duration::from_secs(20);

/// The agents of this computer.
#[derive(Debug, Clone)]
pub struct Agents {
    folders: Vec<PathBuf>,
}

/// An agent could not be asked.
#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    /// Its program is in none of the folders.
    #[error("{0} is not installed: there is no program `{program}`", program = .0.program())]
    NotInstalled(AgentKind),
    /// The system did not start the program.
    #[error("cannot start {agent}: {source}")]
    Start {
        /// The agent.
        agent: AgentKind,
        /// What the system said.
        source: io::Error,
    },
    /// It did not list its models. Most often it is signed out.
    #[error("{agent} lists no models: {reason}. Signed out? Run `{command}`", command = .agent.sign_in_command())]
    NoModels {
        /// The agent.
        agent: AgentKind,
        /// What it said instead.
        reason: String,
    },
}

impl Agents {
    /// Looks in the folders of `PATH` and where the agents' installers put them. An application started
    /// from the Dock needs the second part: its `PATH` has the system folders only.
    #[must_use]
    pub fn discover() -> Self {
        Self::in_folders(folders::usual())
    }

    /// Looks in these folders and nowhere else. With a folder of scripts that play the agents, an
    /// application tests itself without a sign-in.
    #[must_use]
    pub const fn in_folders(folders: Vec<PathBuf>) -> Self {
        Self { folders }
    }

    /// Whether the agent's program is here. It may still be signed out.
    #[must_use]
    pub fn is_installed(&self, agent: AgentKind) -> bool {
        folders::find(agent.program(), &self.folders).is_some()
    }

    /// The agent's models, the one to start with first. Never empty.
    ///
    /// This asks the agent and blocks, for Cursor up to several seconds. Keep the answer.
    pub fn models(&self, agent: AgentKind) -> Result<Vec<Model>, AgentError> {
        let mut command = self.command(agent)?;
        let (arguments, read) = match catalogue::source(agent) {
            Source::Known(models) => return Ok(models),
            Source::Ask(arguments, read) => (arguments, read),
        };
        command.args(arguments);
        let output = worker::output_of(&mut command, LISTING_TIME)
            .map_err(|source| AgentError::Start { agent, source })?;
        let models = read(&output.text);
        if models.is_empty() {
            let said = output.text.lines().find(|line| !line.trim().is_empty());
            let reason = output.complaint.or_else(|| said.map(str::to_owned));
            let reason = reason.unwrap_or_else(|| "it said nothing".to_owned());
            let reason = reason.trim_end_matches('.').to_owned();
            return Err(AgentError::NoModels { agent, reason });
        }
        Ok(models)
    }

    /// Asks an agent. Returns at once; the answer goes to `sink`.
    ///
    /// After an error here, `sink` gets nothing. Otherwise it gets exactly one last event.
    pub fn run(&self, job: &Job, sink: impl Sink) -> Result<Handle, AgentError> {
        let mut command = self.command(job.agent)?;
        let invocation = drivers::invocation(job);
        command
            .args(invocation.arguments)
            .envs(invocation.environment.iter().copied());
        tracing::info!(agent = job.agent.id(), model = %job.model, effort = ?job.effort, "asking");
        worker::start(
            &mut command,
            invocation.input,
            invocation.reader,
            Box::new(sink),
        )
        .map_err(|source| AgentError::Start {
            agent: job.agent,
            source,
        })
    }

    fn command(&self, agent: AgentKind) -> Result<Command, AgentError> {
        let program =
            folders::find(agent.program(), &self.folders).ok_or(AgentError::NotInstalled(agent))?;
        let folder = folders::empty().map_err(|source| AgentError::Start { agent, source })?;
        let mut command = Command::new(program);
        command
            .current_dir(folder)
            .env("PATH", folders::as_path(&self.folders));
        Ok(command)
    }
}
