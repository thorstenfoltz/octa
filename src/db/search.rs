//! One table's search on its server: the database tab's own search filter
//! over every column, the first `limit` matching rows. `None` where the
//! server cannot do it (an engine that does not push down, a regular
//! expression, no columns known); the caller then reads the rows and
//! searches them itself.

use super::pushdown::view::{ServerView, ViewFilter, page_sql};
use super::{DbEngine, qualified_name};
use crate::data::SearchMode;
use crate::data::sources::Find;

pub fn search_sql(
    engine: DbEngine,
    catalog: Option<&str>,
    schema: &str,
    table: &str,
    columns: &[String],
    find: &Find,
    limit: usize,
) -> Option<String> {
    if !engine.pushes_down() || columns.is_empty() {
        return None;
    }
    let filter = match find.mode {
        SearchMode::Plain => ViewFilter::Contains {
            columns: columns.to_vec(),
            needle: find.text.clone(),
            case_sensitive: false,
        },
        SearchMode::Wildcard => ViewFilter::Wildcard {
            columns: columns.to_vec(),
            pattern: find.text.clone(),
            case_sensitive: false,
        },
        SearchMode::Regex => return None,
    };
    let view = ServerView {
        filters: vec![filter],
        ..ServerView::default()
    };
    Some(page_sql(
        engine,
        &view,
        &qualified_name(engine, catalog, schema, table),
        &[],
        limit,
        0,
    ))
}

#[cfg(test)]
#[path = "search_tests.rs"]
mod tests;
