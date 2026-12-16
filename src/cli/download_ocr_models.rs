//! `--download-ocr-models`: fetch the text recognition models without the
//! app, for servers and the Docker image. Into `<settings folder>/cache/ocr`, so
//! `OCTA_CONFIG_DIR` moves them.

use std::sync::atomic::AtomicBool;

use anyhow::{Result, anyhow};
use octa::formats::ocr::models;

pub fn run() -> Result<()> {
    let m = models::Models::real()
        .ok_or_else(|| anyhow!("no settings folder found; set OCTA_CONFIG_DIR"))?;
    if models::state() == models::State::Ready && models::engine().is_ok() {
        println!(
            "The text recognition models are already in {}",
            m.dir.display()
        );
        return Ok(());
    }
    eprintln!(
        "Downloading the text recognition models ({})",
        octa::ui::status_bar::human_size(m.total())
    );
    models::download_into(&m, &AtomicBool::new(false), &|_, _| {})?;
    println!("The text recognition models are now in {}", m.dir.display());
    println!("{} {}", models::CREDIT, models::CREDIT_URL);
    Ok(())
}
