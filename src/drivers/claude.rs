//! Claude Code: `claude --print`.

use super::{Invocation, messages, owned};
use crate::Job;

/// What every run has in common.
///
/// `--bare` would start faster still, but it does not use the sign-in of a subscription.
const ARGUMENTS: [&str; 14] = [
    "--print",
    "--output-format=stream-json",
    "--include-partial-messages",
    "--verbose",
    "--no-session-persistence",
    // Without the user's plugins, hooks and CLAUDE.md. It also starts more than a second faster.
    "--safe-mode",
    "--disable-slash-commands",
    "--setting-sources=user",
    "--tools",
    "",
    "--strict-mcp-config",
    "--mcp-config",
    r#"{"mcpServers":{}}"#,
    "--system-prompt",
];

pub(super) fn invocation(job: &Job) -> Invocation {
    let mut arguments = owned(&ARGUMENTS);
    arguments.push(job.prompt.system.clone());
    arguments.extend(["--model".to_owned(), job.model.clone()]);
    if let Some(effort) = &job.effort {
        arguments.extend(["--effort".to_owned(), effort.clone()]);
    }
    Invocation {
        arguments,
        environment: &[],
        input: job.prompt.message(),
        reader: messages::reader(),
    }
}

#[cfg(test)]
mod tests {
    use crate::AgentKind;
    use crate::drivers::tests::job;

    #[test]
    fn the_job_ends_the_arguments() {
        let with_effort = super::invocation(&job(AgentKind::Claude, Some("high"))).arguments;
        let without = super::invocation(&job(AgentKind::Claude, None)).arguments;

        assert_eq!(
            with_effort[13..],
            [
                "--system-prompt",
                "Be terse.",
                "--model",
                "some-model",
                "--effort",
                "high"
            ]
        );
        assert_eq!(without[15..], ["--model", "some-model"]);
    }
}
