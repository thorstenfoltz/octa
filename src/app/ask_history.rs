//! The questions asked in the two Ask boxes, kept between sessions in
//! `<config_dir>/sql/ask_history.json`, one list per box, most recent first. The
//! `ask_history_limit` setting caps each list, and 0 keeps none.

use serde::{Deserialize, Serialize};

const FILE: octa::config_paths::Item = octa::config_paths::ASK_HISTORY;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct AskHistory {
    pub(crate) sql: Vec<String>,
    pub(crate) filter: Vec<String>,
}

/// Which box a question was asked in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AskBox {
    Sql,
    Filter,
}

impl AskHistory {
    /// The saved questions. A missing or unreadable file reads as none.
    pub(crate) fn load() -> Self {
        // A test must not see the developer's own questions.
        if cfg!(test) {
            return Self::default();
        }
        super::config_json::load(FILE)
    }

    fn save(&self) {
        super::config_json::save(FILE, self);
    }

    fn of(&mut self, which: AskBox) -> &mut Vec<String> {
        match which {
            AskBox::Sql => &mut self.sql,
            AskBox::Filter => &mut self.filter,
        }
    }

    /// Remember `question` as the latest one, once.
    pub(crate) fn record(&mut self, which: AskBox, question: &str, limit: usize) {
        let question = question.trim();
        if question.is_empty() || limit == 0 {
            return;
        }
        let list = self.of(which);
        list.retain(|q| q != question);
        list.insert(0, question.to_string());
        list.truncate(limit);
        self.save();
    }

    pub(crate) fn clear(&mut self, which: AskBox) {
        self.of(which).clear();
        self.save();
    }

    /// Keep no more than the setting allows, and nothing once it is off.
    pub(crate) fn fit(&mut self, limit: usize) {
        if self.sql.len() > limit || self.filter.len() > limit {
            self.sql.truncate(limit);
            self.filter.truncate(limit);
            self.save();
        }
    }
}

#[cfg(test)]
#[path = "ask_history_tests.rs"]
mod tests;
