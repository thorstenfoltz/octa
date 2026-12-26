//! When a cloud library's plain Parquet is read in the bucket, by the private
//! DuckDB session of [`super::lake`], instead of downloaded whole: it is
//! large, and the query needs only a part of it. Everything here errs towards
//! the download, which always answers right.
//!
//! Parquet only. A filter over CSV or JSON reads the whole object anyway, so
//! it would cost the same transfer and leave no full copy behind.

use sha2::{Digest, Sha256};

use super::cache::Request;
use super::pushdown::Need;
use crate::cloud::ObjectEntry;

/// Whether `need` could be met by a part of the table. Asked before anything
/// connects; [`request_for`] decides again with the real columns.
pub fn wants_part(need: &Need) -> bool {
    need.reads && (need.columns.is_some() || !need.conditions.is_empty() || need.limit.is_some())
}

/// Whether `files` are together at least `from` bytes, every one is Parquet
/// DuckDB can be handed by its address, and every size is known.
pub fn large_parquet(files: &[&ObjectEntry], from: u64) -> bool {
    let mut total = 0u64;
    for f in files {
        let Some(size) = f.size else { return false };
        // DuckDB takes `*?[]{}` in an address as a pattern, and `?`, `#` and
        // `%` as parts of a URL: such a key would name other objects.
        let named_plainly = !f.key.contains(['*', '?', '[', ']', '{', '}', '#', '%']);
        if !named_plainly || !super::assign::is_plain_parquet(&f.name) {
            return false;
        }
        total = total.saturating_add(size);
    }
    !files.is_empty() && total >= from
}

/// What to fetch, given what the general narrowing asked for: `None` when
/// that is the whole table after all. `count(*)` names no column, and the
/// general narrowing stands the first one in for it; here no column is read
/// at all, only how many rows there are, and the copy is noted as holding
/// none, so it never serves a query that reads one.
pub fn request_for(
    request: Request,
    select: String,
    need: &Need,
    all: &[String],
) -> Option<(Request, String)> {
    if let (Some(picked), Some(names)) = (&request.columns, &need.columns)
        && request.conditions.is_empty()
        && !picked
            .iter()
            .any(|c| names.contains(&c.to_ascii_lowercase()))
    {
        let limit = request
            .limit
            .map(|n| format!(" LIMIT {n}"))
            .unwrap_or_default();
        return Some((
            Request {
                columns: Some(Default::default()),
                ..request
            },
            format!("SELECT NULL AS octa_row FROM main.lake{limit}"),
        ));
    }
    let every_column = request
        .columns
        .as_ref()
        .is_none_or(|c| c.len() >= all.len());
    (!every_column || !request.conditions.is_empty() || request.limit.is_some())
        .then_some((request, select))
}

/// Whether `request` is the first few rows as they come, which one block of a
/// file (122,880 rows as DuckDB writes them) usually holds. With a condition
/// the rows may be anywhere, so all blocks are read side by side.
pub fn first_rows_only(request: &Request) -> bool {
    request.conditions.is_empty() && request.limit.is_some_and(|n| n <= 100_000)
}

/// One stamp for a table of several objects: it changes when an object does,
/// comes or goes. `None` when one of them cannot tell.
pub fn stamp_of<'a>(files: impl Iterator<Item = (&'a str, Option<String>)>) -> Option<String> {
    let mut hash = Sha256::new();
    for (key, stamp) in files {
        hash.update(key.as_bytes());
        hash.update([0]);
        hash.update(stamp?.as_bytes());
        hash.update([0]);
    }
    Some(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
#[path = "direct_tests.rs"]
mod tests;
