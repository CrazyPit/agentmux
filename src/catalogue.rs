//! Which models an agent has, and how hard each can think.
//!
//! The lists change every few weeks, so they are asked for and not written down here. Claude Code is
//! the exception: it has no such command, and its short names always mean the newest model.

use serde::{Deserialize, Serialize};

use crate::AgentKind;

/// A model of an agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Model {
    /// The name the agent knows it by.
    pub id: String,
    /// The name for people.
    pub label: String,
    /// The levels of effort it takes, the lowest first. Empty when it has none to choose.
    pub efforts: Vec<String>,
    /// The level the agent uses when none is asked for, if it is known.
    pub default_effort: Option<String>,
}

impl Model {
    fn new(id: &str, label: &str) -> Self {
        Self {
            id: id.to_owned(),
            label: label.to_owned(),
            efforts: Vec::new(),
            default_effort: None,
        }
    }

    fn with_efforts(mut self, efforts: &[&str], default: Option<&str>) -> Self {
        self.efforts = efforts.iter().map(|&effort| effort.to_owned()).collect();
        self.default_effort = default.map(str::to_owned);
        self
    }
}

/// How to learn an agent's models.
pub(crate) enum Source {
    /// They are known.
    Known(Vec<Model>),
    /// The agent prints them when started with these arguments. The function reads that.
    Ask(&'static [&'static str], fn(&str) -> Vec<Model>),
}

pub(crate) fn source(agent: AgentKind) -> Source {
    match agent {
        AgentKind::Claude => Source::Known(claude()),
        AgentKind::Codex => Source::Ask(&["debug", "models"], codex),
        AgentKind::Cursor => Source::Ask(&["models"], cursor),
        AgentKind::Grok => Source::Ask(&["models"], grok),
    }
}

fn claude() -> Vec<Model> {
    let names = [
        ("opus", "Opus"),
        ("sonnet", "Sonnet"),
        ("haiku", "Haiku"),
        ("fable", "Fable"),
    ];
    let efforts = ["low", "medium", "high", "xhigh", "max"];
    names
        .map(|(id, label)| Model::new(id, label).with_efforts(&efforts, Some("medium")))
        .into()
}

/// Codex prints its whole catalogue as JSON, hidden models included.
fn codex(output: &str) -> Vec<Model> {
    #[derive(Deserialize)]
    struct Catalogue {
        models: Vec<Entry>,
    }
    #[derive(Deserialize)]
    struct Entry {
        slug: String,
        display_name: String,
        visibility: String,
        #[serde(default)]
        priority: i64,
        default_reasoning_level: Option<String>,
        #[serde(default)]
        supported_reasoning_levels: Vec<Level>,
    }
    #[derive(Deserialize)]
    struct Level {
        effort: String,
    }

    let Ok(catalogue) = serde_json::from_str::<Catalogue>(output) else {
        return Vec::new();
    };
    let mut entries = catalogue.models;
    entries.retain(|entry| entry.visibility == "list");
    entries.sort_by_key(|entry| entry.priority);
    let models = entries.into_iter().map(|entry| Model {
        id: entry.slug,
        label: entry.display_name,
        efforts: entry
            .supported_reasoning_levels
            .into_iter()
            .map(|level| level.effort)
            .collect(),
        default_effort: entry.default_reasoning_level,
    });
    models.collect()
}

/// Cursor prints `id - Label (default)`. The effort is a part of the id there.
fn cursor(output: &str) -> Vec<Model> {
    let models = output.lines().filter_map(|line| {
        let line = without_colours(line);
        let (id, label) = line.trim().split_once(" - ")?;
        let is_id = !id.is_empty() && !id.contains(char::is_whitespace);
        is_id.then(|| Model::new(id, without_notes(label)))
    });
    models.collect()
}

/// Grok prints `* id (default)` under a heading. Signed out, it prints a placeholder there.
fn grok(output: &str) -> Vec<Model> {
    if output.contains("not authenticated") {
        return Vec::new();
    }
    let output = without_colours(output);
    let Some((_, list)) = output.split_once("Available models:") else {
        return Vec::new();
    };
    let ids = list.lines().filter_map(|line| {
        let entry = line.trim().trim_start_matches(['*', '-']).trim();
        let id = without_notes(entry).split_whitespace().next()?;
        Some(Model::new(id, id).with_efforts(&["low", "medium", "high"], None))
    });
    ids.collect()
}

/// Drops ` (default)` or ` (current, default)` from the end of a name. Other brackets belong to it.
fn without_notes(name: &str) -> &str {
    let name = name.trim();
    let notes = [" (default)", " (current)", " (current, default)"];
    notes
        .iter()
        .find_map(|note| name.strip_suffix(note))
        .unwrap_or(name)
}

/// Drops terminal sequences such as `ESC[2K`. Cursor prints them even when nobody looks.
fn without_colours(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut parts = text.split("\u{1b}[");
    plain.push_str(parts.next().unwrap_or_default());
    for part in parts {
        let rest = part.trim_start_matches(|next: char| !next.is_ascii_alphabetic());
        plain.push_str(rest.get(1..).unwrap_or_default());
    }
    plain
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn codex_lists_what_it_shows_the_best_first() {
        let output = r#"{"models":[
            {"slug":"old","display_name":"Old","visibility":"list","priority":7,"default_reasoning_level":"low","supported_reasoning_levels":[{"effort":"low","description":""}]},
            {"slug":"secret","display_name":"Secret","visibility":"hide","priority":0,"supported_reasoning_levels":[]},
            {"slug":"new","display_name":"New","visibility":"list","priority":1,"default_reasoning_level":"medium","supported_reasoning_levels":[{"effort":"low"},{"effort":"medium"}]}
        ]}"#;

        assert_eq!(
            codex(output),
            [
                Model::new("new", "New").with_efforts(&["low", "medium"], Some("medium")),
                Model::new("old", "Old").with_efforts(&["low"], Some("low")),
            ]
        );
    }

    #[test]
    fn cursor_lists_ids_and_names() {
        let output = "\u{1b}[2K\u{1b}[GAvailable models\n\n\
            \u{1b}[36mauto\u{1b}[39m - Auto (current, default)\n\
            claude-opus-5-5-high - Opus 5.5 (High)\n\n\
            Not a model - as the space shows\n\
            Tip: use --model <id> (or /model <id> in interactive mode) to switch.\n";

        assert_eq!(
            cursor(output),
            [
                Model::new("auto", "Auto"),
                Model::new("claude-opus-5-5-high", "Opus 5.5 (High)")
            ]
        );
    }

    #[test]
    fn grok_lists_ids() {
        let output =
            "Default model: grok-a\n\nAvailable models:\n  * grok-a (default)\n  - grok-b\n";
        let model = |id| Model::new(id, id).with_efforts(&["low", "medium", "high"], None);

        assert_eq!(grok(output), [model("grok-a"), model("grok-b")]);
    }

    #[test]
    fn grok_signed_out_has_no_models() {
        let output = "You are not authenticated.\n\nDefault model: default\n\nAvailable models:\n  * default (default)\n";

        assert_eq!(grok(output), []);
    }

    proptest! {
        #[test]
        fn any_output_can_be_read(output in "(.|\n|\u{1b}\\[)*") {
            prop_assert_eq!(codex(&output), []);
            let _any = (cursor(&output), grok(&output));
        }
    }
}
