//! One read of a result, handed on in batches. A connector's `query` and its
//! `fetch_batches` share it: `query` takes one batch cut at the row cap,
//! `fetch_batches` every batch of the whole result. Before, the default
//! `fetch_batches` ran the statement again for every page (`LIMIT .. OFFSET`),
//! which scanned and billed a warehouse table once per 50,000 rows, slowed
//! down with every page, and on an engine reading in parallel (ClickHouse,
//! a Postgres scan joining another) could skip or repeat rows, since nothing
//! orders an unordered query the same way twice.

use anyhow::Result;

use crate::data::{CellValue, ColumnInfo, DataTable};

/// Where a batch goes.
pub(crate) type Sink<'a> = &'a mut dyn FnMut(DataTable) -> Result<()>;

/// Rows of one result, sent on whenever `size` of them are held. A reader
/// sets `columns` once, appends to `rows` and calls [`Batches::settle`]
/// after each page the server returns; it stops reading when
/// [`Batches::done`] says the cap is reached, then calls
/// [`Batches::finish`]. A driver that runs on the shared tokio runtime must
/// call `settle` and `finish` outside `block_on`: the sink may write to
/// another server through that runtime, and a nested `block_on` panics.
pub(crate) struct Batches<'a> {
    pub columns: Vec<ColumnInfo>,
    pub rows: Vec<Vec<CellValue>>,
    size: usize,
    cap: usize,
    sent_rows: usize,
    sent: bool,
    sink: Sink<'a>,
}

impl<'a> Batches<'a> {
    pub(crate) fn new(cap: usize, size: usize, sink: Sink<'a>) -> Self {
        Batches {
            columns: Vec::new(),
            rows: Vec::new(),
            size: size.max(1),
            cap,
            sent_rows: 0,
            sent: false,
            sink,
        }
    }

    /// Rows still wanted before the cap.
    pub(crate) fn room(&self) -> usize {
        self.cap.saturating_sub(self.sent_rows + self.rows.len())
    }

    /// The cap is reached: read no further.
    pub(crate) fn done(&self) -> bool {
        self.room() == 0
    }

    /// Drop what lies past the cap and send every full batch held.
    pub(crate) fn settle(&mut self) -> Result<()> {
        self.rows.truncate(self.cap - self.sent_rows);
        while self.rows.len() >= self.size {
            let rest = self.rows.split_off(self.size);
            let batch = std::mem::replace(&mut self.rows, rest);
            self.send(batch)?;
        }
        Ok(())
    }

    /// Send the rest. A result without rows still sends one empty batch,
    /// which names the columns; `fetch_batches` drops it.
    pub(crate) fn finish(mut self) -> Result<()> {
        self.settle()?;
        if !self.rows.is_empty() || !self.sent {
            let rows = std::mem::take(&mut self.rows);
            self.send(rows)?;
        }
        Ok(())
    }

    fn send(&mut self, rows: Vec<Vec<CellValue>>) -> Result<()> {
        self.sent = true;
        self.sent_rows += rows.len();
        let mut batch = DataTable::empty();
        batch.columns = self.columns.clone();
        batch.rows = rows;
        (self.sink)(batch)
    }
}

/// `query` over a batch reader: everything up to `cap` as one table.
pub(crate) fn one_table(
    cap: usize,
    read: impl FnOnce(usize, usize, Sink<'_>) -> Result<()>,
) -> Result<DataTable> {
    let mut out = DataTable::empty();
    read(cap, usize::MAX, &mut |t| {
        out = t;
        Ok(())
    })?;
    Ok(out)
}

/// `fetch_batches` over a batch reader: the whole result in batches of
/// `size`, without the empty batch [`Batches::finish`] sends for a result
/// with no rows.
pub(crate) fn every_batch(
    size: usize,
    sink: Sink<'_>,
    read: impl FnOnce(usize, usize, Sink<'_>) -> Result<()>,
) -> Result<()> {
    read(usize::MAX, size, &mut |t| {
        if t.row_count() == 0 { Ok(()) } else { sink(t) }
    })
}

#[cfg(test)]
#[path = "batches_tests.rs"]
mod tests;
