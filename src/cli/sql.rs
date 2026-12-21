//! `octa --sql <FILE> --query '<SQL>'` runs a SQL query against a file
//! and prints the result. Extras and ATTACH-ed databases extend the SQL
//! workspace so JOINs and write-back work the same way they do in the GUI
//! and MCP surfaces.
//!
//! Plain single-file invocations (no `--sql-table`, no `--sql-attach`,
//! no `--sql-write-to`) keep the byte-for-byte behaviour of the original
//! one-shot path: the active file is registered as `data`, the query runs,
//! and the result is rendered through the shared output writer.

use std::path::PathBuf;

use anyhow::Context;
use octa::sql::{AttachKind, QueryKind, SqlWorkspace, WriteMode, WriteTarget, sanitize_sql_name};

use super::NamedPath;
use super::OutputFormat;
use super::output::write_table;

/// Where a successful `--sql --sql-write-to ...` should write its result.
/// Built by `Cli::detect_action`; CLI-only because the library type is
/// re-used by both CLI and MCP surfaces under the same name.
#[derive(Debug, Clone)]
pub struct SqlWriteSpec {
    pub path: PathBuf,
    pub schema: Option<String>,
    pub table: String,
    pub mode: WriteMode,
}

/// Everything `--sql` needs, bundled so the function keeps a readable
/// signature as the flag list grows.
pub struct Args {
    /// Empty when the query reads only libraries: there is no `data` then.
    pub path: PathBuf,
    pub query: String,
    pub extras: Vec<NamedPath>,
    pub attachments: Vec<NamedPath>,
    pub write_target: Option<SqlWriteSpec>,
    /// Register the primary file as a scan view instead of loading its rows.
    pub stream: bool,
    /// Print the plan instead of running the query.
    pub explain: bool,
}

/// A plan on stdout: the steps in plain words for the default TSV, the step rows for
/// `-f json` and `-f csv`.
pub(super) fn print_plan(
    plan: &octa::sql::explain::Plan,
    format: OutputFormat,
) -> anyhow::Result<()> {
    match format {
        OutputFormat::Tsv => {
            print!("{}", octa::sql::explain::plain_text(plan));
            Ok(())
        }
        _ => write_table(&octa::sql::explain::steps_table(plan), format),
    }
}

pub fn run(args: Args, format: OutputFormat) -> anyhow::Result<()> {
    let Args {
        path,
        query,
        extras,
        attachments,
        write_target,
        stream,
        explain,
    } = args;
    // Build the workspace and register the primary file as `data`. The
    // primary file is *always* loaded as `data`; this is the contract the
    // single-file form has carried since the CLI shipped.
    let mut ws = SqlWorkspace::new()?;
    ws.set_by_moment(octa::sql::by_moment())?;
    let no_file = path.as_os_str().is_empty();
    // Streaming registers `data` as a view over the file, so an aggregate can
    // cover every row of a file far larger than memory. Only the formats
    // DuckDB can scan qualify; anything else falls back with a note rather
    // than failing, because the query itself is still perfectly runnable.
    let streamed = stream
        && !no_file
        && octa::formats::large::ScanKind::for_path(&path).is_some()
        && ws.add_view_from_scan("data", &path).is_ok();
    if stream && !streamed && !no_file {
        eprintln!(
            "note: --stream does not apply to {}, reading it normally",
            path.display()
        );
    }
    if !streamed && !no_file {
        let active = super::read_table(&path)?;
        ws.set_active_table(&active)?;
    }

    for entry in &extras {
        let sql_name = sanitize_sql_name(&entry.name);
        ws.add_table_from_file(&entry.path, None, &sql_name)
            .with_context(|| {
                format!(
                    "registering extra table '{}' from {}",
                    entry.name,
                    entry.path.display()
                )
            })?;
    }

    for note in ws.renamed_notes() {
        eprintln!("note: {note}");
    }

    for entry in &attachments {
        let kind = AttachKind::from_path(&entry.path);
        let attached = ws.attach(&entry.path, &entry.name, kind).with_context(|| {
            format!(
                "ATTACHing database '{}' from {}",
                entry.name,
                entry.path.display()
            )
        })?;
        for note in attached.left_out_notes() {
            eprintln!("warning: {note}");
        }
    }

    // Saved libraries, minus any name a one-off table above already took.
    // Only the ones the query names are reached.
    let taken: Vec<&str> = extras
        .iter()
        .chain(&attachments)
        .map(|e| e.name.as_str())
        .collect();
    let settings = octa::ui::settings::AppSettings::load();
    let env = octa::sql::library::LibraryEnv::for_query(&settings, &query, false, &taken);
    let used = ws.use_libraries(env, &query)?;
    for note in &used.notes {
        eprintln!("warning: {note}");
    }
    for table in &used.pushed {
        eprintln!(
            "{}",
            octa::i18n::t_english("library.pushed").replace("{table}", table)
        );
    }
    // Parts that ran on their servers are read from their answers.
    let query = used.query;
    // A table DuckDB cannot find may be a library's name mistyped.
    let hint = |e, ws: &SqlWorkspace| {
        octa::sql::library::refs::with_library_hint_err(
            e,
            &settings.libraries,
            ws.libraries(),
            octa::i18n::t_english,
        )
    };

    if explain {
        return print_plan(&ws.explain(&query).map_err(|e| hint(e, &ws))?, format);
    }
    if let Some(target) = write_target {
        let report = ws
            .write_result_to_db(&WriteTarget {
                path: target.path.clone(),
                kind: AttachKind::from_path(&target.path),
                schema: target.schema.clone(),
                table: target.table.clone(),
                mode: target.mode,
                source_query: query.clone(),
                create_schema_if_missing: true,
            })
            .map_err(|e| hint(e, &ws))?;
        eprintln!(
            "wrote {} row(s) to {}",
            report.rows_written, report.target_display
        );
        if report.cut {
            eprintln!(
                "warning: only {} rows were written, because the row cap stopped the read. \
                 Pass --rows all to write them all.",
                report.rows_written
            );
        }
        // Tidy up workspace attachments so the connection releases any
        // file locks on the target / extras before this process exits.
        for entry in &attachments {
            let _ = ws.detach(&entry.name);
        }
        let _ = ws;
        return Ok(());
    }

    let outcome = ws.execute(&query).map_err(|e| hint(e, &ws))?;
    match outcome.kind {
        QueryKind::Select => {
            write_table(&outcome.table, format)?;
        }
        QueryKind::Mutation => {
            if let Some(name) = outcome.created.as_ref() {
                eprintln!("created {name}");
            } else if let Some(n) = outcome.affected {
                eprintln!("{n} rows affected");
            } else {
                eprintln!("mutation completed");
            }
            // Surface the post-mutation `data` contents so the user can
            // pipe it on or compare; mutations against an in-memory
            // workspace are not persisted to the source file by `--sql`.
            write_table(&outcome.table, format)?;
        }
    }
    // The workspace owns its own registration of the underlying data; these
    // bindings only existed to build it.
    let _ = extras;
    let _ = attachments;
    Ok(())
}
