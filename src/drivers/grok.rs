//! Grok Build: `grok --single`.

use super::{Invocation, messages, owned};
use crate::Job;

const ARGUMENTS: [&str; 11] = [
    // Without words after it, the prompt is read from the standard input.
    "--single",
    // The stream of Claude Code, with the same pieces of text.
    "--output-format=streaming-messages-json",
    "--include-partial-messages",
    "--verbatim",
    "--tools=",
    "--disable-web-search",
    "--no-memory",
    "--no-subagents",
    "--no-plan",
    // A tool that is there in spite of all that is refused without a question, and there is no
    // second turn to use its answer.
    "--permission-mode=dontAsk",
    "--max-turns=1",
];

pub(super) fn invocation(job: &Job) -> Invocation {
    let mut arguments = owned(&ARGUMENTS);
    arguments.extend(["--model".to_owned(), job.model.clone()]);
    // Not `--system-prompt`: that one reads a file when the text happens to name one.
    arguments.push(format!("--system-prompt-override={}", job.prompt.system));
    if let Some(effort) = &job.effort {
        arguments.extend(["--reasoning-effort".to_owned(), effort.clone()]);
    }
    Invocation {
        arguments,
        environment: &[("GROK_DISABLE_AUTOUPDATER", "1")],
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
        let arguments = super::invocation(&job(AgentKind::Grok, Some("high"))).arguments;

        assert_eq!(
            arguments[11..],
            [
                "--model",
                "some-model",
                "--system-prompt-override=Be terse.",
                "--reasoning-effort",
                "high"
            ]
        );
    }
}
