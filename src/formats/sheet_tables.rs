//! Several tables on one spreadsheet sheet: blocks of cells with blank rows
//! or blank columns between them, each with a header row of its own.
//!
//! Read as one table such a sheet is a mess: the second table's header lands
//! in the data and the columns of the two run together. This finds the
//! blocks; the Excel reader offers them as tables named
//! [`table_name`] (`Sales, table 2`) beside the sheet itself.
//!
//! The cut is the plain one: split at rows blank across the block, then at
//! columns blank down it, and again inside each piece until nothing splits.
//! What makes it safe on ordinary sheets is the check after it:
//! - a table is at least two rows (a header and a row of data) whose first
//!   row is all text, as a header is;
//! - a piece whose first row holds a number or a date is data that a blank
//!   row cut off, and joins the table above it;
//! - a one-row piece of text (a title, a note under the table) is no table.
//!
//! Only two or more tables count: one table with a title over it is still
//! the sheet the reader always gave.

/// What a cell holds, as far as the cut cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Empty,
    Text,
    /// A number, a date, a true/false: never a header.
    Other,
}

/// A rectangle of the grid, both ends included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    pub top: usize,
    pub left: usize,
    pub bottom: usize,
    pub right: usize,
}

impl Block {
    pub fn rows(&self) -> usize {
        self.bottom - self.top + 1
    }
}

/// The name a table found on `sheet` goes by.
pub fn table_name(sheet: &str, n: usize) -> String {
    format!("{sheet}, table {n}")
}

/// The sheet and the 1-based number in a name [`table_name`] made.
pub fn parse_name(name: &str) -> Option<(&str, usize)> {
    let (sheet, n) = name.rsplit_once(", table ")?;
    let n: usize = n.parse().ok()?;
    (n >= 1).then_some((sheet, n))
}

/// The tables on a sheet, in reading order (top to bottom, then left to
/// right), or nothing when it holds fewer than two. `grid` rows may differ
/// in length; a missing cell is empty.
pub fn find_tables(grid: &[Vec<Kind>]) -> Vec<Block> {
    let width = grid.iter().map(Vec::len).max().unwrap_or(0);
    if grid.is_empty() || width == 0 {
        return Vec::new();
    }
    let at = |r: usize, c: usize| grid[r].get(c).copied().unwrap_or(Kind::Empty);
    let mut pieces = Vec::new();
    cut(
        &at,
        0,
        Block {
            top: 0,
            left: 0,
            bottom: grid.len() - 1,
            right: width - 1,
        },
        &mut pieces,
    );
    let mut tables: Vec<Block> = Vec::new();
    for b in pieces {
        let header_like = (b.left..=b.right).all(|c| at(b.top, c) != Kind::Other);
        if header_like && b.rows() >= 2 {
            tables.push(b);
            continue;
        }
        if header_like {
            // A title or a note: no table, and nothing to join.
            continue;
        }
        // Data cut off by a blank row: it belongs to the table above it.
        if let Some(t) = tables
            .iter_mut()
            .rev()
            .find(|t| t.bottom < b.top && t.left <= b.right && b.left <= t.right)
        {
            t.bottom = t.bottom.max(b.bottom);
            t.left = t.left.min(b.left);
            t.right = t.right.max(b.right);
        }
    }
    if tables.len() < 2 {
        return Vec::new();
    }
    tables
}

/// How deep the cut goes. Real sheets need two or three levels; a crafted
/// staircase of cells could otherwise recurse once per row.
const MAX_DEPTH: usize = 32;

/// Shrink `b` to its filled cells, then split it at blank rows, else at
/// blank columns, and go on inside each piece. Every step makes the pieces
/// smaller, so it ends.
fn cut(at: &impl Fn(usize, usize) -> Kind, depth: usize, b: Block, out: &mut Vec<Block>) {
    let Some(b) = trim(at, b) else { return };
    if depth >= MAX_DEPTH {
        out.push(b);
        return;
    }
    let blank_row = |r: usize| (b.left..=b.right).all(|c| at(r, c) == Kind::Empty);
    let blank_col = |c: usize| (b.top..=b.bottom).all(|r| at(r, c) == Kind::Empty);
    let rows: Vec<bool> = (b.top..=b.bottom).map(blank_row).collect();
    if rows.iter().any(|&blank| blank) {
        for (start, end) in runs(&rows) {
            let piece = Block {
                top: b.top + start,
                bottom: b.top + end,
                ..b
            };
            cut(at, depth + 1, piece, out);
        }
        return;
    }
    let cols: Vec<bool> = (b.left..=b.right).map(blank_col).collect();
    if cols.iter().any(|&blank| blank) {
        for (start, end) in runs(&cols) {
            let piece = Block {
                left: b.left + start,
                right: b.left + end,
                ..b
            };
            cut(at, depth + 1, piece, out);
        }
        return;
    }
    out.push(b);
}

/// The stretches of `false` (not blank) in `blank`, both ends included.
fn runs(blank: &[bool]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, &b) in blank.iter().enumerate() {
        match (b, start) {
            (false, None) => start = Some(i),
            (true, Some(s)) => {
                out.push((s, i - 1));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push((s, blank.len() - 1));
    }
    out
}

/// `b` without its blank outer rows and columns; `None` when all of it is
/// blank.
fn trim(at: &impl Fn(usize, usize) -> Kind, b: Block) -> Option<Block> {
    let filled_row = |r: usize| (b.left..=b.right).any(|c| at(r, c) != Kind::Empty);
    let top = (b.top..=b.bottom).find(|&r| filled_row(r))?;
    let bottom = (top..=b.bottom).rev().find(|&r| filled_row(r))?;
    let filled_col = |c: usize| (top..=bottom).any(|r| at(r, c) != Kind::Empty);
    let left = (b.left..=b.right).find(|&c| filled_col(c))?;
    let right = (left..=b.right).rev().find(|&c| filled_col(c))?;
    Some(Block {
        top,
        left,
        bottom,
        right,
    })
}

#[cfg(test)]
#[path = "sheet_tables_tests.rs"]
mod tests;
