//! The background job behind text recognition in the app: download the
//! models, recognise one file, or both, with progress and Stop. The app and
//! Settings share one handle, so one job runs at a time.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use super::models::{self, Damaged, Models};
use super::{Progress, Stopped};
use crate::i18n::t;
use crate::ui::status_bar::human_size;

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Preparing,
    Downloading { got: u64, total: u64 },
    Recognising { page: usize, pages: usize },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Done {
    /// Recognised and cached: open the file again and the read finds it.
    Recognised(PathBuf),
    /// A download alone (Settings' Download now) finished.
    Downloaded,
    /// The file it was for, when it was for one.
    Stopped(Option<PathBuf>),
    /// The models are there but do not load.
    Damaged(PathBuf),
    DownloadFailed(Option<PathBuf>, String),
    ReadFailed(PathBuf, String),
}

#[derive(Default)]
struct State {
    running: bool,
    file: Option<PathBuf>,
    step: Option<Step>,
    cancel: Arc<AtomicBool>,
    done: Vec<Done>,
    repaint: Option<egui::Context>,
}

#[derive(Clone, Default)]
pub struct Work(Arc<Mutex<State>>);

impl Work {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn set_repaint(&self, ctx: egui::Context) {
        self.lock().repaint = Some(ctx);
    }

    pub fn busy(&self) -> bool {
        self.lock().running
    }

    /// The file being recognised, until [`Work::take_done`] hands it over.
    pub fn file(&self) -> Option<PathBuf> {
        self.lock().file.clone()
    }

    pub fn step(&self) -> Step {
        self.lock().step.clone().unwrap_or(Step::Preparing)
    }

    /// Ask the job to stop; it ends with [`Done::Stopped`] at its next check.
    pub fn stop(&self) {
        self.lock().cancel.store(true, Ordering::Relaxed);
    }

    pub fn take_done(&self) -> Vec<Done> {
        let mut s = self.lock();
        if !s.running {
            s.file = None;
        }
        std::mem::take(&mut s.done)
    }

    fn set_step(&self, step: Step) {
        let mut s = self.lock();
        s.step = Some(step);
        if let Some(ctx) = &s.repaint {
            ctx.request_repaint();
        }
    }

    /// Start a job: download first when `download`, then recognise `path`
    /// when given. False when a job is already running.
    pub fn start(&self, models: Models, download: bool, path: Option<PathBuf>) -> bool {
        let cancel = {
            let mut s = self.lock();
            if s.running {
                return false;
            }
            s.running = true;
            s.file = path.clone();
            s.step = Some(if download {
                Step::Downloading {
                    got: 0,
                    total: models.total(),
                }
            } else {
                Step::Preparing
            });
            s.cancel = Arc::new(AtomicBool::new(false));
            s.cancel.clone()
        };
        let me = self.clone();
        std::thread::spawn(move || {
            // A panic must not leave the job "running" for good.
            let run = || me.run(&models, download, path.clone(), &cancel);
            let done = crate::diagnostics::crash::caught(run).unwrap_or_else(|panic| match &path {
                Some(path) => Done::ReadFailed(path.clone(), panic),
                None => Done::DownloadFailed(None, panic),
            });
            let mut s = me.lock();
            s.running = false;
            s.step = None;
            s.done.push(done);
            if let Some(ctx) = &s.repaint {
                ctx.request_repaint();
            }
        });
        true
    }

    fn run(
        &self,
        models: &Models,
        download: bool,
        path: Option<PathBuf>,
        cancel: &AtomicBool,
    ) -> Done {
        if download {
            let report = |got: u64, total: u64| self.set_step(Step::Downloading { got, total });
            match models::download_into(models, cancel, &report) {
                Ok(()) => {}
                Err(e) if e.is::<Stopped>() => return Done::Stopped(path),
                Err(e) => return Done::DownloadFailed(path, format!("{e:#}")),
            }
        }
        let Some(path) = path else {
            return Done::Downloaded;
        };
        self.set_step(Step::Preparing);
        let page = |page: usize, pages: usize| self.set_step(Step::Recognising { page, pages });
        let progress = Progress {
            cancel,
            page: &page,
        };
        // The worker looks for the models where the job was told to.
        match models::with_dir(&models.dir, || super::warm(&path, &progress)) {
            Ok(()) => Done::Recognised(path),
            Err(e) if e.is::<Stopped>() => Done::Stopped(Some(path)),
            Err(e) if e.is::<Damaged>() => Done::Damaged(path),
            Err(e) => Done::ReadFailed(path, format!("{e:#}")),
        }
    }
}

/// The step in words, for the progress window and the status bar.
pub fn describe(step: &Step) -> String {
    match step {
        Step::Preparing => t("ocr.preparing"),
        Step::Downloading { got, total } => t("ocr.downloading")
            .replace("{got}", &human_size(*got))
            .replace("{total}", &human_size(*total)),
        Step::Recognising { page, pages } => t("ocr.recognising")
            .replace("{page}", &page.to_string())
            .replace("{pages}", &pages.to_string()),
    }
}

/// How far along, 0 to 1; `None` while there is nothing to measure.
pub fn fraction(step: &Step) -> Option<f32> {
    match step {
        Step::Preparing => None,
        Step::Downloading { got, total } => Some(*got as f32 / (*total).max(1) as f32),
        Step::Recognising { page, pages } => {
            Some(page.saturating_sub(1) as f32 / (*pages).max(1) as f32)
        }
    }
}

#[cfg(test)]
#[path = "work_tests.rs"]
mod tests;
