//! The "Ask" path: send the search box's sentence to a chat profile and turn
//! the answer into ordinary filters on the active tab.
//!
//! One request, no tools, no agent loop (see `chat::ask_filter`). The network
//! call runs on a worker thread and the update loop drains the slot, the same
//! shape every other network job in the app uses.

use std::sync::{Arc, Mutex};

use octa::i18n::t;

use crate::app::ask_box::take_answer;
use crate::app::ask_history::AskBox;
use crate::app::chat::ask_filter::{self, AskResult};
use crate::app::chat::{ask, providers};
use crate::app::state::{AskFilterJob, AskNote, AskRun, AskSlot, OctaApp};

impl OctaApp {
    /// Fire one request for the active tab's question. Refuses politely
    /// rather than silently when there is nothing to ask or nobody to ask.
    pub(crate) fn start_ask_filter(&mut self, ctx: &eframe::egui::Context) {
        let tab_idx = self.active_tab;
        if let Some(job) = &self.ask_filter_job {
            // One at a time, see `start_ask_sql`.
            if job.tab_idx != tab_idx {
                self.ask_filter_failed(tab_idx, t("sql.ask_busy"));
            }
            return;
        }
        let Some(tab) = self.tabs.get(tab_idx) else {
            return;
        };
        let question = tab.search_ask_input.trim().to_string();
        if question.is_empty() || tab.table.col_count() == 0 {
            return;
        }
        let (profile, cfg) = match self.ask_profile(&tab.search_ask_profile) {
            Ok(found) => found,
            Err(e) => {
                self.ask_filter_failed(tab_idx, e);
                return;
            }
        };
        let provider_kind = profile.kind;

        // Snapshot the schema, not the table: the request only needs column
        // names, types and a row count, and a few values where Settings
        // allows them.
        let facts = ask_filter::AskFilterFacts {
            columns: tab.table.columns.clone(),
            row_count: tab.table.row_count(),
            samples: if self.settings.ask_sample_values {
                ask::sample_values(&tab.table)
            } else {
                Vec::new()
            },
            today: ask::today(),
        };

        let slot: AskSlot<AskResult> = Arc::new(Mutex::new(None));
        let run = AskRun::start(&profile.name);
        let cancel = Arc::clone(&run.cancel);
        self.ask_history
            .record(AskBox::Filter, &question, self.settings.ask_history_limit);
        self.tabs[tab_idx].search_ask_note = None;
        self.ask_filter_job = Some(AskFilterJob {
            run,
            tab_idx,
            result: Arc::clone(&slot),
        });
        let ctx = ctx.clone();
        let spent = self.ask_meter();
        std::thread::spawn(move || {
            let mut usage = (0u32, 0u32);
            let outcome = ask_filter::ask(
                &ask::Asker {
                    provider: providers::make_provider(provider_kind).as_ref(),
                    cfg: &cfg,
                    cancel: &cancel,
                },
                &facts,
                &question,
                &mut usage,
            );
            spent(usage);
            if let Ok(mut g) = slot.lock() {
                *g = Some(outcome);
            }
            drop(slot);
            ctx.request_repaint();
        });
    }

    /// Say why the question of tab `tab_idx` got no answer. Nothing is applied
    /// on failure: a half-understood sentence must not half-filter the table.
    fn ask_filter_failed(&mut self, tab_idx: usize, why: String) {
        if let Some(tab) = self.tabs.get_mut(tab_idx) {
            tab.search_ask_note = Some(AskNote::failed(why));
        }
    }

    /// The line's Cancel: forget the question that is out. It stays in the box.
    pub(crate) fn cancel_ask_filter(&mut self) {
        self.ask_filter_job = None;
    }

    /// Poll the in-flight request. Called once per frame from the update loop.
    pub(crate) fn drain_ask_filter(&mut self) {
        let Some(outcome) = self
            .ask_filter_job
            .as_ref()
            .and_then(|j| take_answer(&j.result))
        else {
            return;
        };
        let Some(job) = self.ask_filter_job.take() else {
            return;
        };
        match outcome {
            Ok(result) => self.apply_ask_result(job.tab_idx, result),
            Err(e) => {
                self.ask_filter_failed(job.tab_idx, format!("{}: {e}", t("search.ask_failed")))
            }
        }
    }

    /// Apply a parsed answer to the tab that asked. Every condition lands as
    /// an ordinary, editable filter, so a wrong guess is visible and
    /// repairable rather than magic.
    fn apply_ask_result(&mut self, tab_idx: usize, result: AskResult) {
        let sort = result.sort;
        let Some(tab) = self.tabs.get_mut(tab_idx) else {
            return;
        };
        let applied = result.predicates.len() + result.values.len();
        tab.predicate_filters = result.predicates;
        for (col, allowed) in result.values {
            tab.column_filters
                .insert(col, allowed.into_iter().collect());
        }
        tab.search_ask_note = Some(AskNote {
            text: t("search.ask_applied").replace("{n}", &applied.to_string()),
            failed: false,
            undo: None,
        });
        tab.filter_dirty = true;
        if let Some((col, ascending)) = sort {
            self.sort_tab_rows(tab_idx, &[(col, ascending)]);
        }
    }
}

// The stand-in program is a shell script.
#[cfg(all(test, unix))]
#[path = "ask_filter_job_tests.rs"]
mod tests;
