//! The SQL panel's "Ask" path: send the question box's sentence to a chat
//! profile and splice the answer into the editor.
//!
//! One request, no tools, no agent loop (see `chat::ask_sql`). The network
//! call runs on a worker thread and the update loop drains the slot, the same
//! shape `ask_filter_job` uses. The query is never run: the user reads it and
//! presses Run.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use octa::i18n::t;

use crate::app::ask_box::{take_answer, within};
use crate::app::ask_history::AskBox;
use crate::app::chat::{ask, ask_sql, providers};
use crate::app::state::{
    AskNote, AskRun, AskSlot, AskSqlJob, LastSqlAsk, OctaApp, SqlAnswer, TabState,
};
use octa::db::{DbConnection, DbConnector, QueryLanguage};

/// Schemas described when nothing of the connection is open in the sidebar.
/// A Postgres server rarely has more; a warehouse would, which is what the
/// sidebar route is for.
const MAX_FALLBACK_SCHEMAS: usize = 20;

/// How long the question waits for the database's foreign keys. They make a
/// join better, and reading them has to wait for whatever else is using the
/// connection: a table still loading, a running query, a warehouse waking up.
/// Ask waited for that without a word and without an end, and dropped every
/// question asked meanwhile (user, 2026-11-24).
const KEYS_LIMIT: Duration = Duration::from_secs(5);

/// Documents read from a MongoDB collection the question names, for the names
/// of its fields: MongoDB keeps no list of them. Their values are not sent.
const FIELD_SAMPLE: usize = 200;

impl OctaApp {
    /// Fire one request for the SQL panel's question box.
    pub(crate) fn start_ask_sql(&mut self, ctx: &eframe::egui::Context, question: String) {
        let question = question.trim().to_string();
        if question.is_empty() {
            return;
        }
        let tab_idx = self.active_tab;
        if let Some(job) = &self.ask_sql_job {
            // One at a time. On its own tab the line under the box says what
            // is going on; elsewhere nothing would.
            if job.tab_idx != tab_idx {
                self.ask_sql_failed(tab_idx, t("sql.ask_busy"));
            }
            return;
        }
        let Some(tab) = self.tabs.get(tab_idx) else {
            return;
        };
        // A server queried in its own language gets its query in that one.
        let language = tab
            .sql_target
            .as_deref()
            .and_then(|id| self.find_db_conn(id))
            .and_then(|c| c.engine.query_language())
            .unwrap_or_default();
        let shell = language == QueryLanguage::MongoShell;
        // Ask never picks a table itself. Beside the tab's own table the
        // workspace's are extra ones it may join; with no table of its own,
        // only one the question names is described. Told about the others, the
        // model used one of them for a question about none.
        let chosen = crate::app::sql_panel::ask_table_chosen(tab);
        let workspace_tables: Vec<(String, Vec<(String, String)>)> = tab
            .sql_workspace
            .as_ref()
            .map(|ws| {
                ws.schema_overview(ask_sql::MAX_WORKSPACE_TABLES, |name| {
                    chosen || ask_sql::names_table(&question, name)
                })
                .into_iter()
                .map(|(name, cols)| {
                    (
                        name,
                        cols.into_iter().map(|c| (c.name, c.data_type)).collect(),
                    )
                })
                .collect()
            })
            .unwrap_or_default();

        // Where the answer goes. Same `load_state` read the autocomplete uses,
        // and the same fall back to the end of the text when the editor has
        // never held the cursor.
        let editor_id = crate::view_modes::sql::editor_id(tab.sql.id);
        let insert_at = eframe::egui::TextEdit::load_state(ctx, editor_id)
            .and_then(|s| s.cursor.char_range())
            .map(|r| {
                let char_idx = r.primary.index.0;
                tab.sql
                    .query
                    .char_indices()
                    .nth(char_idx)
                    .map(|(i, _)| i)
                    .unwrap_or(tab.sql.query.len())
            })
            .unwrap_or(tab.sql.query.len());

        // Where the query will run decides how it must be spelled. Same
        // columns either way; only the address and the dialect change.
        let origin = crate::app::sql_panel::server_origin(tab);
        // Pointed at a connection the tab has no table on: look there for the
        // tables the question names, in the schemas the user has opened in the
        // Databases sidebar. The listing is already cached, so choosing them
        // costs nothing; the columns are read on the worker.
        let server_scan = match (origin, tab.sql_target.as_deref()) {
            (None, Some(id)) => {
                let Some(conn) = self.find_db_conn(id) else {
                    self.ask_sql_failed(tab_idx, t("sql.server_conn_gone"));
                    return;
                };
                let mut by_catalog: std::collections::BTreeMap<Option<String>, Vec<String>> =
                    Default::default();
                if let Ok(m) = self.db_browser.listings.lock() {
                    for ((cid, path), state) in m.iter() {
                        if cid != &conn.id
                            || !matches!(state, crate::app::db_browser::DbListState::Tables(..))
                        {
                            continue;
                        }
                        match crate::app::db_browser::split_path(path).as_slice() {
                            [cat, sch] => by_catalog
                                .entry(Some(cat.to_string()))
                                .or_default()
                                .push(sch.to_string()),
                            [sch] => by_catalog.entry(None).or_default().push(sch.to_string()),
                            _ => {}
                        }
                    }
                }
                Some((conn, by_catalog))
            }
            _ => None,
        };
        let (table_name, dialect) = match origin {
            Some(origin) => {
                let conn = self
                    .settings
                    .db_connections
                    .iter()
                    .find(|c| c.id == origin.conn_id);
                let engine = conn.map(|c| c.engine.label()).unwrap_or("SQL");
                let name = if shell {
                    octa::db::mongo_shell::collection_ref(
                        &origin.schema,
                        &origin.table,
                        conn.map(|c| c.database.as_str()).unwrap_or_default(),
                    )
                } else if origin.schema.is_empty() {
                    origin.table.clone()
                } else {
                    format!("{}.{}", origin.schema, origin.table)
                };
                (name, engine.to_string())
            }
            None => match &server_scan {
                Some((conn, _)) => (String::new(), conn.engine.label().to_string()),
                None => ("data".to_string(), "DuckDB".to_string()),
            },
        };

        // Whether the neighbours can be asked about at all. Only a
        // server-mode query can join them: the local DuckDB workspace holds
        // this tab's table alone, so naming a sibling there would produce SQL
        // that cannot run. An unqualified table (no schema) is skipped too,
        // because `relationships::scan` addresses everything as
        // `schema.table` and nothing would match. So is an engine with no
        // foreign keys at all: `scan` reads the columns first and only then
        // discovers it has no keys to read, which would be a wasted catalog
        // sweep on every question asked against ClickHouse, Trino or Athena.
        let rel_scan = match crate::app::sql_panel::server_origin(tab) {
            Some(origin) if !origin.schema.is_empty() => self
                .settings
                .db_connections
                .iter()
                .find(|c| c.id == origin.conn_id && c.engine.has_foreign_keys())
                .cloned()
                .map(|conn| {
                    (
                        conn,
                        origin.catalog.clone(),
                        origin.schema.clone(),
                        format!("{}.{}", origin.schema, origin.table),
                    )
                }),
            _ => None,
        };

        // The tab's own Ask profile, picked in the combo beside the box. It
        // is seeded from `chat_active_profile`, so an untouched tab still
        // asks whatever the chat panel is set to.
        // `tab_idx`, not `active_tab`: the rest of this function already
        // reads the tab the question was typed on, and they must not diverge.
        let (profile, cfg) = match self.ask_profile(&self.tabs[tab_idx].sql_ask_profile) {
            Ok(found) => found,
            Err(e) => {
                self.ask_sql_failed(tab_idx, e);
                return;
            }
        };
        let provider_kind = profile.kind;

        // Snapshot the schema, not the table. `total_rows` is the file's own
        // size; `row_count()` is whatever is loaded, which for a live database
        // tab is one page. Sending a page size as a table size told the model
        // a 40-million-row table had 100,000 rows, so send nothing instead.
        // A tab aimed at another connection has no table there; its own
        // columns would describe the wrong database.
        let (columns, row_count) = if server_scan.is_some() {
            (Vec::new(), None)
        } else {
            (
                tab.table.columns.clone(),
                tab.table.total_rows.or(if tab.db_origin.is_some() {
                    None
                } else {
                    Some(tab.table.row_count())
                }),
            )
        };

        let samples = if self.settings.ask_sample_values && !columns.is_empty() {
            ask::sample_values(&tab.table)
        } else {
            Vec::new()
        };
        let editor = tab.sql.query.clone();
        let previous = tab
            .sql_ask_last
            .as_ref()
            .filter(|last| editor.contains(&last.sql))
            .map(|last| last.question.clone());
        // DuckDB can be asked whether it would take the query, as long as
        // every table the query may name is described here in full. A server
        // is not asked: that would wake a warehouse for a question.
        // ponytail: a library's `lib.table` tables are not rebuilt for the
        // check, so with one described nothing is checked.
        let checkable = origin.is_none()
            && server_scan.is_none()
            && workspace_tables.len() < ask_sql::MAX_WORKSPACE_TABLES
            && !workspace_tables.iter().any(|(name, _)| name.contains('.'));

        let slot: AskSlot<SqlAnswer> = Arc::new(Mutex::new(None));
        let run = AskRun::start(&profile.name);
        let (cancel, reading) = (Arc::clone(&run.cancel), Arc::clone(&run.reading));
        self.ask_history
            .record(AskBox::Sql, &question, self.settings.ask_history_limit);
        self.tabs[tab_idx].sql_ask_note = None;
        self.ask_sql_job = Some(AskSqlJob {
            run,
            tab_idx,
            insert_at,
            question: question.clone(),
            result: Arc::clone(&slot),
        });
        let ctx = ctx.clone();
        let cache = self.db_conn_cache.clone();
        let settings = self.settings.clone();
        let spent = self.ask_meter();
        std::thread::spawn(move || {
            reading.store(
                rel_scan.is_some() || server_scan.is_some(),
                Ordering::Relaxed,
            );
            // Two catalog queries, no table data, on the connection the tab
            // already uses. It runs here rather than on the UI thread because
            // it is a round trip, and it is allowed to fail or to take too
            // long: a catalog the user cannot read is no reason to refuse the
            // question, so the fallback is the prompt as it was before
            // neighbours existed.
            let related = rel_scan
                .and_then(|(conn, catalog, schema, label)| {
                    let (cache, settings) = (cache.clone(), settings.clone());
                    let scanned = within(KEYS_LIMIT, move || {
                        let secret =
                            octa::ui::settings::db_secrets::get_db_secret(&conn.id, &settings);
                        let ssh =
                            octa::ui::settings::db_secrets::get_ssh_secret(&conn.id, &settings);
                        cache.with_conn(&conn, secret.as_deref(), ssh.as_deref(), |c| {
                            octa::db::relationships::scan(
                                c,
                                catalog.as_deref(),
                                std::slice::from_ref(&schema),
                            )
                        })
                    });
                    match scanned {
                        Some(Ok((cols, fks))) => {
                            Some(ask_sql::related_tables_block(&label, &cols, &fks))
                        }
                        Some(Err(e)) => {
                            tracing::warn!("ask sql: reading the foreign keys failed: {e:#}");
                            None
                        }
                        None => {
                            tracing::warn!("ask sql: reading the foreign keys took too long");
                            None
                        }
                    }
                })
                .unwrap_or_default();
            // The server's tables the question names, for a tab aimed at a
            // connection it has no table on. None named is an empty block and a
            // query with placeholder names. A failed read still refuses: that
            // server is where the query is meant to run. It may take as long
            // as any other statement on that connection.
            let server_block = server_scan.map(|(conn, mut by_catalog)| {
                let limit = Duration::from_secs(u64::from(conn.query_timeout_secs.max(1)));
                let name = conn.name.clone();
                let asked = question.clone();
                within(limit, move || {
                    let secret = octa::ui::settings::db_secrets::get_db_secret(&conn.id, &settings);
                    let ssh = octa::ui::settings::db_secrets::get_ssh_secret(&conn.id, &settings);
                    cache
                        .with_conn(&conn, secret.as_deref(), ssh.as_deref(), |c| {
                            // Nothing opened in the sidebar: a two-level engine
                            // can list its own schemas; a catalog engine cannot
                            // know which catalog is meant.
                            if by_catalog.is_empty() && !conn.engine.has_catalogs() {
                                let mut s = c.list_schemas(None)?;
                                s.truncate(MAX_FALLBACK_SCHEMAS);
                                by_catalog.insert(None, s);
                            }
                            if shell {
                                let schemas: Vec<String> =
                                    by_catalog.values().flatten().cloned().collect();
                                return mongo_collections(c, &conn, &schemas, &asked);
                            }
                            let mut blocks = String::new();
                            for (cat, schemas) in &by_catalog {
                                let (cols, fks) = if conn.engine.has_foreign_keys() {
                                    octa::db::relationships::scan(c, cat.as_deref(), schemas)?
                                } else {
                                    (
                                        octa::db::relationships::scan_columns(
                                            c,
                                            cat.as_deref(),
                                            schemas,
                                            None,
                                        )?,
                                        Vec::new(),
                                    )
                                };
                                blocks.push_str(&ask_sql::server_tables_block(
                                    cat.as_deref(),
                                    &cols,
                                    &fks,
                                    &asked,
                                ));
                            }
                            Ok(blocks)
                        })
                        .map_err(|e| format!("{e:#}"))
                })
                .unwrap_or_else(|| Err(t("sql.ask_db_slow").replace("{conn}", &name)))
            });
            reading.store(false, Ordering::Relaxed);
            let outcome = match server_block {
                Some(Err(e)) => Err(e),
                _ if cancel.load(Ordering::Relaxed) => return,
                block => {
                    let facts = ask_sql::AskSqlFacts {
                        table_name,
                        dialect,
                        columns,
                        row_count,
                        related,
                        workspace: match block {
                            Some(Ok(block)) => block,
                            // The local workspace is not where the query runs.
                            _ if shell => String::new(),
                            _ => ask_sql::workspace_block(&workspace_tables),
                        },
                        samples,
                        editor,
                        previous,
                        today: ask::today(),
                        language,
                    };
                    let no_schema = facts.no_schema();
                    let check = |sql: &str| {
                        // Octa reads a shell query itself, so it can say
                        // whether it would run without asking the server.
                        if shell {
                            return octa::db::mongo_shell::check(sql);
                        }
                        if !checkable {
                            return Ok(());
                        }
                        match octa::sql::SqlWorkspace::check_query(
                            &facts.columns,
                            &workspace_tables,
                            sql,
                        ) {
                            // Placeholder names are nobody's tables.
                            Err(e) if no_schema && !e.contains("Parser Error") => Ok(()),
                            other => other,
                        }
                    };
                    let mut usage = (0u32, 0u32);
                    let answer = ask_sql::ask(
                        &ask::Asker {
                            provider: providers::make_provider(provider_kind).as_ref(),
                            cfg: &cfg,
                            cancel: &cancel,
                        },
                        &ask_sql::build_prompt(&facts),
                        &question,
                        language,
                        &check,
                        &mut usage,
                    );
                    spent(usage);
                    answer.map(|a| SqlAnswer {
                        sql: a.sql,
                        complaint: a.complaint,
                        no_schema,
                        shell,
                    })
                }
            };
            if let Ok(mut g) = slot.lock() {
                *g = Some(outcome);
            }
            drop(slot);
            ctx.request_repaint();
        });
    }

    /// Say under the box of tab `tab_idx` why its question got no answer.
    fn ask_sql_failed(&mut self, tab_idx: usize, why: String) {
        if let Some(tab) = self.tabs.get_mut(tab_idx) {
            tab.sql_ask_note = Some(AskNote::failed(why));
        }
    }

    /// The box's Cancel: forget the question that is out. It stays in the box.
    pub(crate) fn cancel_ask_sql(&mut self) {
        self.ask_sql_job = None;
    }

    /// Poll the in-flight request. Called once per frame from the update loop.
    pub(crate) fn drain_ask_sql(&mut self) {
        let Some(outcome) = self
            .ask_sql_job
            .as_ref()
            .and_then(|j| take_answer(&j.result))
        else {
            return;
        };
        let Some(job) = self.ask_sql_job.take() else {
            return;
        };
        match outcome {
            Ok(answer) => {
                if let Some(tab) = self.tabs.get_mut(job.tab_idx) {
                    put_answer(tab, &job, answer);
                }
            }
            // The editor belongs to the user: on failure it is left exactly
            // as it was.
            Err(e) => self.ask_sql_failed(job.tab_idx, format!("{}: {e}", t("sql.ask_failed"))),
        }
    }
}

/// The MongoDB collections of `schemas` the question names, each as a query
/// spells it, with the fields of its first [`FIELD_SAMPLE`] documents.
fn mongo_collections(
    c: &mut dyn DbConnector,
    conn: &DbConnection,
    schemas: &[String],
    question: &str,
) -> anyhow::Result<String> {
    let mut found = Vec::new();
    'all: for schema in schemas {
        for coll in c.list_tables(None, schema)? {
            if found.len() == ask_sql::MAX_WORKSPACE_TABLES {
                break 'all;
            }
            if !ask_sql::names_table(question, &coll) {
                continue;
            }
            let name = octa::db::mongo_shell::collection_ref(schema, &coll, &conn.database);
            let first = c.query(&format!("{name}.find({{}}).limit({FIELD_SAMPLE})"))?;
            let fields = first.columns.into_iter().map(|f| (f.name, f.data_type));
            found.push((name, fields.collect()));
        }
    }
    Ok(ask_sql::collections_block(&found))
}

/// Put the query into the editor: in place of the one Ask wrote before, while
/// that one is still there unchanged, else at the cursor.
fn put_answer(tab: &mut TabState, job: &AskSqlJob, answer: SqlAnswer) {
    let before = tab.sql.query.clone();
    let own = tab
        .sql_ask_last
        .as_ref()
        .filter(|last| before.matches(&last.sql).count() == 1);
    tab.sql.query = match own {
        Some(last) => before.replacen(&last.sql, &answer.sql, 1),
        None => ask_sql::splice_at(&before, job.insert_at, &answer.sql),
    };
    tab.sql.focus_pending = true;
    let mut text = t("sql.ask_done")
        .replace("{who}", &job.run.who)
        .replace("{time}", &job.run.seconds());
    if answer.no_schema {
        text.push('\n');
        text.push_str(&t("sql.ask_no_table_done"));
    }
    if let Some(complaint) = &answer.complaint {
        text.push('\n');
        let key = if answer.shell {
            "sql.ask_check_failed_shell"
        } else {
            "sql.ask_check_failed"
        };
        text.push_str(&t(key).replace("{error}", complaint));
    }
    tab.sql_ask_note = Some(AskNote {
        text,
        failed: answer.complaint.is_some(),
        undo: Some((before, tab.sql.query.clone())),
    });
    tab.sql_ask_last = Some(LastSqlAsk {
        question: job.question.clone(),
        sql: answer.sql,
    });
}

// The stand-in program is a shell script.
#[cfg(all(test, unix))]
#[path = "ask_sql_job_tests.rs"]
pub(crate) mod tests;
