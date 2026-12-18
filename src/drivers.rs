//! How to start each agent and how to read it, one file per agent.
//!
//! - in: a [`Job`] and one line of the agent's output at a time;
//! - out: an [`Invocation`], and [`Signal`]s;
//! - not here: processes (`worker`) and the lists of models (`catalogue`).
//!
//! The source text of a job is often something a stranger wrote. So every agent is started without
//! tools, or with the strictest mode it has, and never with a flag that approves what the model asks for.

mod claude;
mod codex;
mod cursor;
mod grok;
mod messages;

use crate::{AgentKind, Job};

/// Everything the worker needs to run an agent once.
pub(crate) struct Invocation {
    pub(crate) arguments: Vec<String>,
    pub(crate) environment: &'static [(&'static str, &'static str)],
    /// The prompt goes to the standard input: arguments have a size limit and every user of the
    /// computer can read them.
    pub(crate) input: String,
    pub(crate) reader: Reader,
}

/// Reads one line of output. It remembers what it must of the lines before.
pub(crate) type Reader = Box<dyn FnMut(&str) -> Vec<Signal> + Send>;

/// What a line of output means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Signal {
    /// A piece of the answer.
    Text(String),
    /// The agent has trouble and goes on trying.
    Retrying(String),
    /// The answer is complete.
    Finished,
    /// The agent gave up, for this reason.
    Failed(String),
}

pub(crate) fn invocation(job: &Job) -> Invocation {
    match job.agent {
        AgentKind::Claude => claude::invocation(job),
        AgentKind::Codex => codex::invocation(job),
        AgentKind::Cursor => cursor::invocation(job),
        AgentKind::Grok => grok::invocation(job),
    }
}

fn owned(arguments: &[&str]) -> Vec<String> {
    arguments
        .iter()
        .map(|&argument| argument.to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::Prompt;

    pub(super) fn job(agent: AgentKind, effort: Option<&str>) -> Job {
        Job {
            agent,
            model: "some-model".to_owned(),
            effort: effort.map(str::to_owned),
            prompt: Prompt {
                system: "Be terse.".to_owned(),
                instruction: "Translate".to_owned(),
                source: "Hi".to_owned(),
            },
        }
    }

    /// Everything the lines mean, in order.
    pub(super) fn read_all(reader: Reader, lines: &str) -> Vec<Signal> {
        lines.lines().flat_map(reader).collect()
    }

    pub(super) fn text(text: &str) -> Signal {
        Signal::Text(text.to_owned())
    }

    #[test]
    fn no_agent_may_approve_its_own_tools() {
        for agent in AgentKind::ALL {
            let arguments = invocation(&job(agent, None)).arguments;
            for approves in [
                "--force",
                "-f",
                "--yolo",
                "--always-approve",
                "bypassPermissions",
            ] {
                assert!(
                    !arguments.iter().any(|argument| argument == approves),
                    "{agent}"
                );
            }
        }
    }

    #[test]
    fn the_users_text_is_not_in_the_arguments() {
        for agent in AgentKind::ALL {
            let invocation = invocation(&job(agent, None));
            assert!(
                !invocation
                    .arguments
                    .iter()
                    .any(|argument| argument.contains("Translate"))
            );
            assert!(
                invocation
                    .input
                    .contains("Instruction: Translate\n\nSource:\nHi")
            );
        }
    }

    proptest! {
        #[test]
        fn any_line_can_be_read(lines in proptest::collection::vec(".*", 0..8)) {
            for agent in AgentKind::ALL {
                let mut reader = invocation(&job(agent, None)).reader;
                for line in &lines {
                    prop_assert_eq!(reader(line), vec![]);
                }
            }
        }
    }
}
