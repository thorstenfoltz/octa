//! Which reads on this thread stopped at the row cap, and which folder reads
//! left files of another format out.
//!
//! A table holding part of its file looks exactly like a whole one, and most of
//! what is computed from one gives no hint: a check says all clear, a conversion
//! writes a short file. `read_table_auto` writes here, and each surface says so its
//! own way once an action is done (stderr on the CLI, a note in an MCP answer).

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use crate::data::DataTable;

/// A GUI session reads for as long as it runs and nobody takes these.
const MAX_REMEMBERED: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub struct PartialRead {
    pub path: PathBuf,
    pub rows: usize,
}

thread_local! {
    static READS: RefCell<Vec<PartialRead>> = const { RefCell::new(Vec::new()) };
}

/// Remember `table` when it holds only part of `path`.
pub fn note(path: &Path, table: &DataTable) {
    if !table.is_partial() {
        return;
    }
    READS.with_borrow_mut(|reads| {
        if reads.len() < MAX_REMEMBERED && !reads.iter().any(|r| r.path == path) {
            reads.push(PartialRead {
                path: path.to_path_buf(),
                rows: table.row_count(),
            });
        }
    });
}

/// Remember that `label` (a library table as a query writes it) was cut at
/// `rows` by the row cap, for the same notes a cut file read gets.
pub fn note_cut(label: &str, rows: usize) {
    READS.with_borrow_mut(|reads| {
        let path = PathBuf::from(label);
        if reads.len() < MAX_REMEMBERED && !reads.iter().any(|r| r.path == path) {
            reads.push(PartialRead { path, rows });
        }
    });
}

/// The reads remembered since the last call.
pub fn take() -> Vec<PartialRead> {
    READS.take()
}

/// A folder read as one table that left out the data files of another
/// format than most of them (`files`, relative to `dir`).
#[derive(Debug, Clone, PartialEq)]
pub struct LeftOut {
    pub dir: PathBuf,
    pub files: Vec<String>,
}

thread_local! {
    static LEFT_OUT: RefCell<Vec<LeftOut>> = const { RefCell::new(Vec::new()) };
}

/// Remember that a read of `dir` left `files` out.
pub fn note_left_out(dir: &Path, files: Vec<String>) {
    if files.is_empty() {
        return;
    }
    LEFT_OUT.with_borrow_mut(|left| {
        if left.len() < MAX_REMEMBERED && !left.iter().any(|l| l.dir == dir) {
            left.push(LeftOut {
                dir: dir.to_path_buf(),
                files,
            });
        }
    });
}

/// The folder reads that left files out since the last call.
pub fn take_left_out() -> Vec<LeftOut> {
    LEFT_OUT.take()
}

thread_local! {
    static PAGES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static LAYOUT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static DAMAGE: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn push_note(notes: &'static std::thread::LocalKey<RefCell<Vec<String>>>, path: &Path, note: &str) {
    let note = format!("{}: {note}", path.display());
    notes.with_borrow_mut(|notes| {
        if notes.len() < MAX_REMEMBERED && !notes.contains(&note) {
            notes.push(note);
        }
    });
}

/// Remember what there is to say about the pages of `path`: scanned ones
/// that were not read, or were read by text recognition.
pub fn note_pages(path: &Path, note: &str) {
    push_note(&PAGES, path, note);
}

/// The notes about pages since the last call.
pub fn take_pages() -> Vec<String> {
    PAGES.take()
}

/// Remember what the shape of the table read from `path` does not show: what
/// Excel hides in the sheet (rows, columns, sheets), which the table holds all
/// the same, or the columns added for a CSV's longer rows.
pub fn note_layout(path: &Path, note: &str) {
    push_note(&LAYOUT, path, note);
}

/// The notes about what Excel hides since the last call.
pub fn take_layout() -> Vec<String> {
    LAYOUT.take()
}

/// Remember what the read of `table` from `path` noticed was wrong with the file.
pub fn note_damage(path: &Path, table: &DataTable) {
    if let Some(note) = super::damage::note(table) {
        push_note(&DAMAGE, path, &note);
    }
}

/// The notes about damaged files since the last call.
pub fn take_damage() -> Vec<String> {
    DAMAGE.take()
}

#[cfg(test)]
#[path = "partial_reads_tests.rs"]
mod tests;
