//! The agents this crate can drive, and their names.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Which console agent to drive. Its serialised form is its [`id`](Self::id).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    /// Anthropic's Claude Code.
    #[default]
    Claude,
    /// OpenAI's Codex.
    Codex,
    /// Cursor Agent.
    Cursor,
    /// xAI's Grok Build.
    Grok,
}

impl AgentKind {
    /// Every agent, in the order to show them.
    pub const ALL: [Self; 4] = [Self::Claude, Self::Codex, Self::Cursor, Self::Grok];

    /// The name for files and messages between programs. It never changes.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
            Self::Grok => "grok",
        }
    }

    /// The name for people.
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Cursor => "Cursor",
            Self::Grok => "Grok",
        }
    }

    /// The program that is the agent.
    #[must_use]
    pub const fn program(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Cursor => "cursor-agent",
            Self::Grok => "grok",
        }
    }

    /// What a person types once in a terminal to sign in.
    #[must_use]
    pub const fn sign_in_command(self) -> &'static str {
        match self {
            Self::Claude => "claude auth login",
            Self::Codex => "codex login",
            Self::Cursor => "cursor-agent login",
            Self::Grok => "grok login",
        }
    }
}

impl fmt::Display for AgentKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.display_name())
    }
}

/// The text is not the [`id`](AgentKind::id) of an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("unknown agent")]
pub struct UnknownAgent;

impl FromStr for AgentKind {
    type Err = UnknownAgent;

    fn from_str(id: &str) -> Result<Self, UnknownAgent> {
        Self::ALL
            .into_iter()
            .find(|agent| agent.id() == id)
            .ok_or(UnknownAgent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_has_one_id_in_text_and_in_json() {
        for agent in AgentKind::ALL {
            assert_eq!(agent.id().parse(), Ok(agent));
            let json = serde_json::to_string(&agent).unwrap();
            assert_eq!(json, format!("\"{}\"", agent.id()));
        }
        assert_eq!("Claude".parse::<AgentKind>(), Err(UnknownAgent));
    }
}
