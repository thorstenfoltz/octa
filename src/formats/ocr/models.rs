//! The two text recognition models: where they live, how they are fetched
//! and checked, and the engine built from them.
//!
//! The ocrs author asks tools that ship ocrs to host their own copy of the
//! models, so Octa's own release is tried first and the author's bucket
//! second. Both serve the same files, pinned by size and SHA-256.

use std::cell::RefCell;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result, anyhow, bail};
use sha2::{Digest as _, Sha256};

use super::Stopped;
use crate::i18n::t;

/// One model file, pinned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFile {
    pub name: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
}

pub const DETECTION: ModelFile = ModelFile {
    name: "text-detection.onnx",
    sha256: "a917b23dbd9524b465df7e922641b3ff2981623df4ded5a0234004ef2fee7cfe",
    bytes: 2_499_479,
};

pub const RECOGNITION: ModelFile = ModelFile {
    name: "text-recognition.onnx",
    sha256: "86c145c2edb96c8caed5b1ebb8f44d706408922211451c309c625157dd6061c5",
    bytes: 9_713_177,
};

pub const FILES: &[ModelFile] = &[DETECTION, RECOGNITION];

/// Tried in order, each followed by `/<file name>`.
pub const SOURCES: &[&str] = &[
    "https://github.com/thorstenfoltz/octa/releases/download/ocr-models-1",
    "https://ocrs-models.s3-accelerate.amazonaws.com",
];

/// Replaces [`SOURCES`] when set: a test's stand-in server, or a mirror.
pub const BASE_ENV: &str = "OCTA_OCR_BASE_URL";

/// The attribution the model licence (CC BY-SA 4.0) asks for.
pub const CREDIT: &str =
    "Ocrs models, trained on the HierText dataset by Google Research. Licensed under CC BY-SA 4.0.";
pub const CREDIT_URL: &str = "https://github.com/robertknight/ocrs-models";

pub fn total_bytes() -> u64 {
    FILES.iter().map(|f| f.bytes).sum()
}

/// Where the models go and come from.
#[derive(Debug, Clone)]
pub struct Models {
    pub dir: PathBuf,
    pub bases: Vec<String>,
    pub files: Vec<ModelFile>,
}

impl Models {
    /// The real models in the real folder. `None` when there is no
    /// settings folder (no home directory and no `OCTA_CONFIG_DIR`).
    pub fn real() -> Option<Models> {
        let bases = match std::env::var(BASE_ENV) {
            Ok(b) if !b.trim().is_empty() => vec![b],
            _ => SOURCES.iter().map(|s| s.to_string()).collect(),
        };
        Some(Models {
            dir: dir()?,
            bases,
            files: FILES.to_vec(),
        })
    }

    pub fn total(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }
}

thread_local! {
    static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// Run `f` with the models looked for in `dir` on this thread. Tests point
/// it at an empty folder so no test reads the developer's own models; the
/// background job sets the folder of the thread that started it.
pub fn with_dir<T>(dir: &Path, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<PathBuf>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let old = self.0.take();
            DIR.with(|d| *d.borrow_mut() = old);
        }
    }
    let _restore = Restore(DIR.with(|d| d.borrow_mut().replace(dir.to_path_buf())));
    f()
}

/// `<settings folder>/cache/ocr`, or the folder [`with_dir`] set on this thread.
pub fn dir() -> Option<PathBuf> {
    DIR.with(|d| d.borrow().clone())
        .or_else(|| crate::config_paths::OCR.path())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Missing,
    Ready,
    /// Some file is there but not every file has its pinned size.
    Damaged,
}

/// Judged by file sizes: a download is checked by its hash before it is
/// kept, so a wrong size means a file was changed or cut since. A file of
/// the right size that does not load shows up in [`engine`] as [`Damaged`].
pub fn state_in(dir: &Path, files: &[ModelFile]) -> State {
    let sizes: Vec<Option<u64>> = files
        .iter()
        .map(|f| std::fs::metadata(dir.join(f.name)).ok().map(|m| m.len()))
        .collect();
    if sizes.iter().all(Option::is_none) {
        State::Missing
    } else if files.iter().zip(&sizes).all(|(f, s)| *s == Some(f.bytes)) {
        State::Ready
    } else {
        State::Damaged
    }
}

pub fn state() -> State {
    dir().map_or(State::Missing, |d| state_in(&d, FILES))
}

pub fn ready() -> bool {
    state() == State::Ready
}

pub fn stored_bytes_in(dir: &Path, files: &[ModelFile]) -> u64 {
    files
        .iter()
        .filter_map(|f| std::fs::metadata(dir.join(f.name)).ok())
        .map(|m| m.len())
        .sum()
}

/// Fetch every file into `m.dir`, each from the first address that has it,
/// each checked against its SHA-256 before it replaces anything. A stop or
/// a failure leaves no partial file behind. `progress(got, total)` in bytes.
pub fn download_into(m: &Models, cancel: &AtomicBool, progress: &dyn Fn(u64, u64)) -> Result<()> {
    std::fs::create_dir_all(&m.dir).with_context(|| format!("creating {}", m.dir.display()))?;
    let total = m.total();
    let mut done = 0;
    for f in &m.files {
        let mut failures = Vec::new();
        let mut fetched = None;
        for base in &m.bases {
            match fetch_one(base, f, &m.dir, cancel, &|got| progress(done + got, total)) {
                Ok(tmp) => {
                    fetched = Some(tmp);
                    break;
                }
                Err(e) if e.is::<Stopped>() => return Err(e),
                Err(e) => failures.push(format!("{e:#}")),
            }
        }
        let Some(tmp) = fetched else {
            bail!("{}", failures.join("; "));
        };
        let target = m.dir.join(f.name);
        tmp.persist(&target)
            .map_err(|e| e.error)
            .with_context(|| format!("writing {}", target.display()))?;
        done += f.bytes;
        progress(done, total);
    }
    reset_engine();
    Ok(())
}

fn fetch_one(
    base: &str,
    f: &ModelFile,
    dir: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(u64),
) -> Result<tempfile::NamedTempFile> {
    use crate::reference::download::{agent, user_agent};
    let url = format!("{}/{}", base.trim_end_matches('/'), f.name);
    let mut resp = agent()
        .get(&url)
        .header("User-Agent", user_agent().as_str())
        .call()
        .map_err(|e| anyhow!("{url}: {e}"))?;
    // One byte over the pinned size is enough to know it is the wrong file.
    let mut body = resp.body_mut().with_config().limit(f.bytes + 1).reader();
    let mut tmp = tempfile::NamedTempFile::new_in(dir).context("creating a temporary file")?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut got = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Stopped.into());
        }
        let n = body
            .read(&mut buf)
            .with_context(|| format!("reading {url}"))?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        tmp.write_all(&buf[..n])
            .context("writing a temporary file")?;
        got += n as u64;
        progress(got);
    }
    let sum: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if sum != f.sha256 {
        bail!("{url}: not the expected file (SHA-256 {sum})");
    }
    Ok(tmp)
}

/// Remove the models, and their folder once it is empty.
pub fn delete_in(dir: &Path, files: &[ModelFile]) -> Result<()> {
    for f in files {
        let path = dir.join(f.name);
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("removing {}", path.display())),
        }
    }
    // Only succeeds on an empty folder, which is the point.
    let _ = std::fs::remove_dir(dir);
    reset_engine();
    Ok(())
}

/// Models that are there but do not load.
#[derive(Debug)]
pub struct Damaged;

impl std::fmt::Display for Damaged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&t("ocr.damaged"))
    }
}

impl std::error::Error for Damaged {}

/// The engine of the folder last asked for, built once (loading reads 12 MB).
static ENGINE: Mutex<Option<(PathBuf, Arc<ocrs::OcrEngine>)>> = Mutex::new(None);

/// The engine for this thread's model folder. Missing models are an error
/// that says how to get them; models that do not load are [`Damaged`].
pub fn engine() -> Result<Arc<ocrs::OcrEngine>> {
    let dir = dir().ok_or_else(|| anyhow!(t("ocr.needs_models")))?;
    let mut slot = ENGINE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((d, e)) = slot.as_ref()
        && *d == dir
    {
        return Ok(e.clone());
    }
    match state_in(&dir, FILES) {
        State::Missing => bail!(t("ocr.needs_models")),
        State::Damaged => return Err(Damaged.into()),
        State::Ready => {}
    }
    // The model runtime is third-party code reading a file from disk.
    let built = crate::diagnostics::crash::caught(|| -> Result<ocrs::OcrEngine> {
        let detection_model = rten::Model::load_file(dir.join(DETECTION.name))?;
        let recognition_model = rten::Model::load_file(dir.join(RECOGNITION.name))?;
        Ok(ocrs::OcrEngine::new(ocrs::OcrEngineParams {
            detection_model: Some(detection_model),
            recognition_model: Some(recognition_model),
            alphabet: Some(super::ALPHABET.to_string()),
            ..Default::default()
        })?)
    });
    let Ok(Ok(engine)) = built else {
        return Err(Damaged.into());
    };
    let engine = Arc::new(engine);
    *slot = Some((dir, engine.clone()));
    Ok(engine)
}

/// Forget the built engine, after a download or a delete.
pub fn reset_engine() {
    *ENGINE.lock().unwrap_or_else(|p| p.into_inner()) = None;
}

#[cfg(test)]
#[path = "models_tests.rs"]
mod tests;
