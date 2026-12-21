//! JSON documents as rows and back, for the engines that store documents and
//! speak JSON over HTTP: Elasticsearch, OpenSearch, Amazon DynamoDB, Azure
//! Cosmos DB and Google Firestore. Each driver first turns its own wire form
//! into plain JSON objects (DynamoDB's `{"S": ..}`, Firestore's
//! `{"stringValue": ..}`); from there the rules are the same as MongoDB's in
//! `mongodb.rs`, which keeps its own BSON path.
//!
//! A document holds whichever fields it likes, so a full read cannot know
//! its columns before the last document. [`Spool`] keeps the documents in a
//! temporary file while the columns are collected, then hands them out in
//! batches that all carry the same columns: the collection is read once.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, BufWriter, Seek, Write};

use anyhow::{Context, Result};
use serde_json::{Map, Value};

use crate::data::{CellValue, ColumnInfo, DataTable};

/// One document: its fields in the order the server sent them.
pub(crate) type Document = Map<String, Value>;

/// What a JSON value is, for typing its column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Int,
    Float,
    Bool,
    Text,
}

fn kind_of(v: &Value) -> Option<Kind> {
    Some(match v {
        Value::Null => return None,
        Value::Bool(_) => Kind::Bool,
        Value::Number(n) if n.is_i64() => Kind::Int,
        Value::Number(_) => Kind::Float,
        Value::String(_) | Value::Array(_) | Value::Object(_) => Kind::Text,
    })
}

/// The column type for the kinds a field holds: one kind keeps its type,
/// whole and fractional numbers together make a double, anything else mixed
/// is text.
fn column_type(kinds: &HashSet<Kind>) -> &'static str {
    let numbers = kinds.iter().all(|k| matches!(k, Kind::Int | Kind::Float));
    match () {
        _ if kinds.is_empty() => "Utf8",
        _ if numbers && kinds.contains(&Kind::Float) => "Float64",
        _ if numbers => "Int64",
        _ if kinds.len() == 1 && kinds.contains(&Kind::Bool) => "Boolean",
        _ => "Utf8",
    }
}

/// One JSON value as a cell. Objects and arrays stay JSON text, which the
/// JSON view and a write back read as the value they were.
fn json_cell(v: &Value) -> CellValue {
    match v {
        Value::Null => CellValue::Null,
        Value::Bool(b) => CellValue::Bool(*b),
        Value::Number(n) => match n.as_i64() {
            Some(i) => CellValue::Int(i),
            // A whole number past i64 has no exact cell: its text keeps it.
            None if n.is_u64() => CellValue::String(n.to_string()),
            None => n
                .as_f64()
                .map_or_else(|| CellValue::String(n.to_string()), CellValue::Float),
        },
        Value::String(s) => CellValue::String(s.clone()),
        Value::Array(_) | Value::Object(_) => CellValue::Nested(v.to_string()),
    }
}

/// A cell put into the type its column settled on, so every batch of a full
/// read carries the types its first did.
fn fit(cell: CellValue, data_type: &str) -> CellValue {
    match (cell, data_type) {
        (CellValue::Null, _) => CellValue::Null,
        (CellValue::Int(i), "Float64") => CellValue::Float(i as f64),
        (c @ (CellValue::String(_) | CellValue::Nested(_)), "Utf8") => c,
        (c, "Utf8") => CellValue::String(c.to_string()),
        (c, _) => c,
    }
}

/// The columns of a set of documents, gathered one document at a time.
#[derive(Default)]
pub(crate) struct Columns {
    names: Vec<String>,
    seen: HashSet<String>,
    kinds: HashMap<String, HashSet<Kind>>,
}

impl Columns {
    pub(crate) fn add(&mut self, doc: &Document) {
        for (k, v) in doc {
            if self.seen.insert(k.clone()) {
                self.names.push(k.clone());
            }
            if let Some(kind) = kind_of(v) {
                self.kinds.entry(k.clone()).or_default().insert(kind);
            }
        }
    }

    /// The settled columns: the fields named in `first` that occur (the
    /// document's key, in the driver's order), then the rest in the order
    /// they first appeared.
    pub(crate) fn finish(mut self, first: &[&str]) -> Vec<ColumnInfo> {
        let mut names: Vec<String> = first
            .iter()
            .filter(|f| self.seen.contains(**f))
            .map(|f| f.to_string())
            .collect();
        names.extend(
            std::mem::take(&mut self.names)
                .into_iter()
                .filter(|n| !first.contains(&n.as_str())),
        );
        names
            .into_iter()
            .map(|n| ColumnInfo {
                data_type: column_type(&self.kinds.remove(&n).unwrap_or_default()).to_string(),
                name: n,
            })
            .collect()
    }
}

/// Documents as a table with the given columns.
fn table_with(docs: &[Document], columns: &[ColumnInfo]) -> DataTable {
    let mut table = DataTable::empty();
    table.rows = docs
        .iter()
        .map(|d| {
            columns
                .iter()
                .map(|c| {
                    d.get(&c.name)
                        .map_or(CellValue::Null, |v| fit(json_cell(v), &c.data_type))
                })
                .collect()
        })
        .collect();
    table.columns = columns.to_vec();
    table
}

/// Documents as a table: the `first` fields, then the others in the order
/// they first appear. For one page of a read, whose columns are its own.
pub(crate) fn documents_table(docs: &[Document], first: &[&str]) -> DataTable {
    let mut columns = Columns::default();
    docs.iter().for_each(|d| columns.add(d));
    table_with(docs, &columns.finish(first))
}

/// Documents kept on disk while a full read collects its columns.
///
/// ponytail: one collection's documents fill the temporary folder once;
/// a server that can list its fields up front (MongoDB) needs no spool.
pub(crate) struct Spool {
    out: BufWriter<std::fs::File>,
    columns: Columns,
}

impl Spool {
    pub(crate) fn new() -> Result<Self> {
        // An unnamed file: nothing to clean up, nothing another program can open.
        let file = tempfile::tempfile().context("making a temporary file for the documents")?;
        Ok(Self {
            out: BufWriter::new(file),
            columns: Columns::default(),
        })
    }

    pub(crate) fn push(&mut self, doc: &Document) -> Result<()> {
        self.columns.add(doc);
        // A JSON string never holds a raw line break, so one line is one document.
        serde_json::to_writer(&mut self.out, doc)?;
        self.out.write_all(b"\n")?;
        Ok(())
    }

    /// Hand the documents to `sink` in batches of `batch_rows`, every batch
    /// with the same columns (see [`Columns::finish`] for `first`).
    pub(crate) fn replay(
        self,
        first: &[&str],
        batch_rows: usize,
        sink: &mut dyn FnMut(DataTable) -> Result<()>,
    ) -> Result<()> {
        let columns = self.columns.finish(first);
        let mut file = self.out.into_inner().map_err(|e| e.into_error())?;
        file.rewind()?;
        let batch_rows = batch_rows.max(1);
        let mut batch: Vec<Document> = Vec::with_capacity(batch_rows.min(10_000));
        for line in BufReader::new(file).lines() {
            batch.push(serde_json::from_str(&line?)?);
            if batch.len() >= batch_rows {
                sink(table_with(&std::mem::take(&mut batch), &columns))?;
            }
        }
        if !batch.is_empty() {
            sink(table_with(&batch, &columns))?;
        }
        Ok(())
    }
}

/// A cell as the JSON value a document stores. A JSON-text cell (a nested
/// value as Octa read it) goes back as the object or array it was; a decimal
/// goes as a number when a number holds it exactly, else as its text; dates
/// and times as ISO 8601 text (JSON has none), bytes as base64.
pub(crate) fn cell_json(c: &CellValue, column: &ColumnInfo) -> Value {
    use base64::Engine as _;
    // A zoned column's cells are clocks in its zone, a date here is UTC. Text
    // that names its own zone says as much in a document, and stays.
    let utc = crate::data::timestamp_timezone(&column.data_type)
        .and_then(|_| crate::data::date_infer::utc_cell(c, &column.data_type));
    let c = utc.as_ref().unwrap_or(c);
    match c {
        CellValue::Null => Value::Null,
        CellValue::Int(i) => Value::from(*i),
        CellValue::Float(f) => serde_json::Number::from_f64(*f)
            .map_or_else(|| Value::String(f.to_string()), Value::Number),
        CellValue::Bool(b) => Value::Bool(*b),
        CellValue::String(s) => {
            if crate::data::decimal::decimal_parts(&column.data_type).is_some() {
                exact_number(s).unwrap_or_else(|| Value::String(s.clone()))
            } else {
                Value::String(s.clone())
            }
        }
        CellValue::Nested(s) => {
            serde_json::from_str(s).unwrap_or_else(|_| Value::String(s.clone()))
        }
        CellValue::DateTime(s) => Value::String(s.trim().replacen(' ', "T", 1)),
        CellValue::Binary(b) => Value::String(base64::engine::general_purpose::STANDARD.encode(b)),
        CellValue::Date(_) | CellValue::Time(_) | CellValue::Duration(_) => {
            Value::String(c.to_string())
        }
    }
}

/// `text` as a JSON number when one holds it exactly (`12.50` is `12.5`);
/// `None` for digits a double would round.
pub(crate) fn exact_number(text: &str) -> Option<Value> {
    match crate::data::decimal::server_decimal_cell(text) {
        CellValue::Int(i) => Some(Value::from(i)),
        CellValue::Float(f) => serde_json::Number::from_f64(f).map(Value::Number),
        _ => None,
    }
}

/// A new document id for a row that brings none: 32 random hex digits.
pub(crate) fn new_id() -> String {
    use rand::RngExt;
    format!("{:032x}", rand::rng().random::<u128>())
}

/// Row `r` of `data` as a document, every column a field.
pub(crate) fn row_document(data: &DataTable, r: usize) -> Document {
    data.columns
        .iter()
        .enumerate()
        .map(|(c, col)| {
            let cell = data.get(r, c).unwrap_or(&CellValue::Null);
            (col.name.clone(), cell_json(cell, col))
        })
        .collect()
}

#[cfg(test)]
#[path = "documents_tests.rs"]
mod tests;
