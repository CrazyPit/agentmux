//! What an agent is asked to do.

use crate::AgentKind;

/// One question to one agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// Who answers.
    pub agent: AgentKind,
    /// The [`id`](crate::Model::id) of one of the agent's models.
    pub model: String,
    /// How hard the model thinks: one of the model's [`efforts`](crate::Model::efforts). Without it
    /// the agent decides.
    pub effort: Option<String>,
    /// What to do.
    pub prompt: Prompt,
}

/// What the model reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    /// The rules of the application. Cursor has no place for them, so there they stand in front of
    /// the instruction.
    pub system: String,
    /// What the user wants.
    pub instruction: String,
    /// The text to work on. It may be empty.
    pub source: String,
}

impl Prompt {
    /// The instruction and the text as one message.
    pub(crate) fn message(&self) -> String {
        if self.source.trim().is_empty() {
            self.instruction.clone()
        } else {
            format!(
                "Instruction: {}\n\nSource:\n{}",
                self.instruction, self.source
            )
        }
    }

    /// The same with the rules in front, for an agent that takes no system prompt.
    pub(crate) fn message_with_rules(&self) -> String {
        format!("{}\n\n---\n\n{}", self.system, self.message())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt(source: &str) -> Prompt {
        Prompt {
            system: "Be terse.".to_owned(),
            instruction: "Translate".to_owned(),
            source: source.to_owned(),
        }
    }

    #[test]
    fn the_text_follows_the_instruction() {
        assert_eq!(
            prompt("Hi").message(),
            "Instruction: Translate\n\nSource:\nHi"
        );
        assert_eq!(
            prompt("Hi").message_with_rules(),
            "Be terse.\n\n---\n\nInstruction: Translate\n\nSource:\nHi"
        );
    }

    #[test]
    fn a_blank_text_is_left_out() {
        assert_eq!(prompt(" \n\t").message(), "Translate");
    }
}
