//! [`dispatch`]: run one [`Action`] and turn its result into an exit code.
//!
//! Split out of `cli/mod.rs`, which had grown to 2,376 lines holding the whole
//! clap surface, the action enum, the detection pass and the dispatcher in one
//! file. Code moved unchanged.

use std::process::ExitCode;

use super::*;

/// Run an action. Returns an `ExitCode` so `main` can exit with the right
/// status; failures map to `ExitCode::FAILURE`. The `Action::Mcp` arm is
/// never reached here - `main.rs` peels it off before calling `dispatch`
/// because it needs to spin up a tokio runtime that the rest of the CLI
/// (and the GUI) deliberately avoid initialising.
///
/// `rows_override`, when `Some(n)`, installs an
/// [`InitialLoadRowsGuard`](octa::formats::InitialLoadRowsGuard) that lifts
/// the process-wide initial-load cap to `n` for the lifetime of the
/// handler. The guard is dropped (and the cap restored) before this function
/// returns.
pub fn dispatch(action: Action, format: OutputFormat, rows_override: Option<usize>) -> ExitCode {
    let rows_override = if reads_the_whole_file(&action) {
        rows_override.or(Some(usize::MAX))
    } else {
        rows_override
    };
    let warn = rows_change_the_answer(&action);
    let _rows_guard = rows_override.map(octa::formats::InitialLoadRowsGuard::new);
    let code = run_action(action, format);
    // A folder of data files is read as its most common format; the files of
    // any other are named, as the GUI names them in a banner.
    for left in octa::formats::partial_reads::take_left_out() {
        eprintln!(
            "note: {} file(s) in {} are of another format and were left out: {}",
            left.files.len(),
            left.dir.display(),
            left.files.join(", ")
        );
    }
    let pages = octa::formats::partial_reads::take_pages();
    for note in pages
        .into_iter()
        .chain(octa::formats::partial_reads::take_layout())
    {
        eprintln!("note: {note}");
    }
    for damage in octa::formats::partial_reads::take_damage() {
        eprintln!("warning: {damage}");
    }
    for lost in octa::formats::emptied::take() {
        eprintln!("warning: {lost}");
    }
    // The run folder of tables libraries fetched, unless they are kept.
    octa::sql::library::cache::LibraryCache::global().shutdown();
    if warn {
        for read in octa::formats::partial_reads::take() {
            eprintln!(
                "warning: only the first {} rows of {} were read, so this result covers those \
                 rows only. Pass --rows all to read the whole file.",
                read.rows,
                read.path.display()
            );
        }
    }
    code
}

/// What stops short here gives a wrong answer or loses rows with nothing to show
/// for it: a check says all clear, a conversion writes a short file. So these read
/// everything unless --rows says otherwise. A database on the other side of a diff
/// stays capped, since that side is a download.
fn reads_the_whole_file(action: &Action) -> bool {
    match action {
        Action::Partition { .. }
        | Action::Tail { .. }
        | Action::Check { .. }
        | Action::CheckReferences(_)
        | Action::DriftReport { .. }
        | Action::Convert { .. }
        | Action::BatchConvert { .. }
        | Action::Harmonise { .. }
        | Action::Pseudonymize { .. }
        | Action::RestoreValues(_)
        | Action::Sepa(_) => true,
        Action::Diff { db_b, .. } => db_b.is_none(),
        _ => false,
    }
}

/// Whether a capped read can change what this action says. The first rows are the
/// first rows however many were read, and the columns are the same; `--describe`
/// reports the cap as a field of its own.
fn rows_change_the_answer(action: &Action) -> bool {
    !matches!(
        action,
        Action::Schema { .. }
            | Action::ExportSchema { .. }
            | Action::CompareSchemas { .. }
            | Action::ValidateSchema { .. }
            | Action::SchemaDrift { .. }
            | Action::Describe { .. }
    ) && !matches!(action, Action::Head { sort, .. } if sort.by.is_empty())
}

/// Prints why an action failed. A closed pipe (`octa .. | head`) is the reader
/// having seen enough, not a failure to report; and with `2>&1 | head` stderr
/// is that closed pipe too, where `eprintln!` panics.
fn say_error(e: &anyhow::Error) {
    let closed_pipe = e.chain().any(|c| {
        c.downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::BrokenPipe)
    });
    if !closed_pipe {
        eprintln!("error: {e:#}");
    }
}

fn run_action(action: Action, format: OutputFormat) -> ExitCode {
    // --validate-schema and --batch-convert decide their own exit codes
    // (schema drift, or a run where some items failed), so they are pulled
    // out of the success/failure mapping below.
    if let Action::ValidateSchema {
        path,
        schema_file,
        table,
    } = action
    {
        return match validate_schema::run(path, schema_file, table, format) {
            Ok(code) => code,
            Err(e) => {
                say_error(&e);
                ExitCode::FAILURE
            }
        };
    }
    if let Action::SchemaDrift {
        dir,
        recursive,
        ignore_case,
    } = action
    {
        return match schema_drift::run(
            dir,
            octa::data::schema_drift::DriftOptions {
                ignore_case,
                recursive,
            },
            format,
        ) {
            Ok(code) => code,
            Err(e) => {
                say_error(&e);
                ExitCode::FAILURE
            }
        };
    }
    // Orphan rows are a gate, not a report: a build that finds them should
    // fail, the way --validate-schema and --check do.
    // A step that could not run is a failure: nothing was written.
    if let Action::Recipe { recipe, input, out } = action {
        return match recipe::run(recipe, input, out, format) {
            Ok(code) => code,
            Err(e) => {
                say_error(&e);
                ExitCode::FAILURE
            }
        };
    }
    // Open conflicts are a failure, which is what makes this usable as a git
    // merge driver.
    // Overlaps found are a failure, so a script can gate on them.
    if let Action::Overlaps(args) = action {
        return match overlaps::run(*args, format) {
            Ok(code) => code,
            Err(e) => {
                say_error(&e);
                ExitCode::FAILURE
            }
        };
    }
    if let Action::Merge(args) = action {
        return match merge::run(*args, format) {
            Ok(code) => code,
            Err(e) => {
                say_error(&e);
                ExitCode::FAILURE
            }
        };
    }
    if let Action::CheckReferences(args) = action {
        return match referential::run(*args, format) {
            Ok(code) => code,
            Err(e) => {
                say_error(&e);
                ExitCode::FAILURE
            }
        };
    }
    // A difference, a missing copy or an incomplete listing is a failure.
    if let Action::CompareFolders { roots, recursive } = action {
        return match compare_folders::run(roots, recursive, format) {
            Ok(code) => code,
            Err(e) => {
                say_error(&e);
                ExitCode::FAILURE
            }
        };
    }
    if let Action::Check { path, rules } = action {
        return match check::run(path, rules, format) {
            Ok(code) => code,
            Err(e) => {
                say_error(&e);
                ExitCode::FAILURE
            }
        };
    }
    if let Action::DriftReport {
        path_a,
        path_b,
        fail_on,
    } = action
    {
        return match drift::run(path_a, path_b, fail_on, format) {
            Ok(code) => code,
            Err(e) => {
                say_error(&e);
                ExitCode::FAILURE
            }
        };
    }
    if let Action::Harmonise {
        dir,
        out_dir,
        combine,
        target_file,
        recursive,
        ignore_case,
        overwrite,
        write_options,
    } = action
    {
        return match harmonise::run(
            harmonise::Args {
                dir,
                out_dir,
                combine,
                target_file,
                recursive,
                ignore_case,
                overwrite,
            },
            format,
            &write_options,
        ) {
            Ok(code) => code,
            Err(e) => {
                say_error(&e);
                ExitCode::FAILURE
            }
        };
    }
    if let Action::DbExport {
        conn,
        catalog,
        schema,
        tables,
        out_dir,
        format,
        overwrite,
        write_options,
    } = action
    {
        let request = octa::db::export::ExportRequest {
            catalog,
            schema,
            tables,
            dir: out_dir,
            format,
            overwrite,
            options: write_options,
        };
        return match db::run_export(conn, request) {
            Ok(code) => code,
            Err(e) => {
                say_error(&e);
                ExitCode::FAILURE
            }
        };
    }
    if let Action::BatchConvert {
        inputs,
        out_dir,
        target_ext,
        overwrite,
        write_options,
        password_env,
    } = action
    {
        return match batch_convert::run(
            inputs,
            out_dir,
            target_ext,
            overwrite,
            write_options,
            password_env,
        ) {
            Ok(code) => code,
            Err(e) => {
                say_error(&e);
                ExitCode::FAILURE
            }
        };
    }
    let result = match action {
        Action::Schema { path, table } => schema::run(path, table, format),
        Action::Head {
            path,
            table,
            n,
            sort,
        } => head::run(path, table, n, sort, format),
        Action::Tail { path, table, n } => tail::run(path, table, n, format),
        Action::Sample {
            path,
            table,
            n,
            seed,
        } => sample::run(path, table, n, seed, format),
        Action::Convert {
            input,
            output,
            to,
            write_options,
            sort,
            password_env,
        } => convert::run(input, output, to, write_options, sort, password_env),
        Action::Sql {
            path,
            query,
            extras,
            attachments,
            write_target,
            stream,
            explain,
        } => sql::run(
            sql::Args {
                path,
                query,
                extras,
                attachments,
                write_target,
                stream,
                explain,
            },
            format,
        ),
        Action::ExportSchema { path, target } => export_schema::run(path, target),
        Action::CompareSchemas {
            path_a,
            path_b,
            table_a,
            table_b,
        } => compare_schemas::run(path_a, path_b, table_a, table_b, format),
        Action::CompareDistributions(args) => distribution_compare::run(*args, format),
        Action::TestData(args) => test_data::run(*args, format),
        Action::Shapes(args) => shapes::run(*args, format),
        Action::Lookups(args) => lookups::run(*args, format),
        Action::CellHistory(args) => cell_history::run(*args, format),
        Action::SpatialJoin(args) => spatial_join::run(*args, format),
        Action::Forecast(args) => forecast::run(*args, format),
        Action::Seasonality(args) => super::seasonality::run(*args, format),
        Action::Rfm(args) => super::rfm::run(*args, format),
        Action::Bands(args) => super::bands::run(*args, format),
        Action::ConvertUnits(args) => super::convert_units::run(*args, format),
        Action::Sepa(args) => super::sepa::run(*args),
        Action::Reference(args) => super::reference::run(*args, format),
        // Handled above: it decides its own exit code.
        Action::CheckReferences(_) => unreachable!("returned early"),
        Action::Merge(_) => unreachable!("returned early"),
        Action::Overlaps(_) => unreachable!("returned early"),
        Action::Recipe { .. } => unreachable!("returned early"),
        Action::Diff {
            path_a,
            path_b,
            db_b,
            mode,
            on,
            options,
        } => diff::run(path_a, path_b, db_b, mode, on, options, format),
        Action::Describe {
            path,
            table,
            sample_rows,
            deep,
        } => describe::run(path, table, sample_rows, deep, format),
        Action::UniqueColumns {
            path,
            table,
            max_combo,
        } => unique_columns::run(path, table, max_combo, format),
        Action::Anonymize { spec, file } => anonymize::run(spec, file, format),
        Action::Pseudonymize {
            args,
            prefix,
            extend,
        } => pseudonymize::run(args, prefix, extend, format),
        Action::RestoreValues(args) => restore_values::run(args, format),
        Action::Union {
            files,
            union_file,
            drop,
            cast,
            ignore_case,
        } => union::run(files, union_file, drop, cast, ignore_case, format),
        Action::Join {
            files,
            join_file,
            join_on,
            join_type,
        } => join::run(files, join_file, join_on, join_type, format),
        Action::Dedupe {
            path,
            dedupe_on,
            dedupe_keep,
            merge,
            merge_rules,
            merge_newest_by,
        } => dedupe::run(
            path,
            dedupe_on,
            dedupe_keep,
            dedupe::Merging {
                on: merge,
                rules: merge_rules,
                newest_by: merge_newest_by,
            },
            format,
        ),
        Action::Impute { path, specs } => impute::run(path, specs, format),
        Action::HashColumns {
            path,
            columns,
            algo,
            delimiter,
            null_text,
            trim,
            upper,
            name,
        } => hash_columns::run(
            path,
            hash_columns::Options {
                columns,
                algo,
                delimiter,
                null_text,
                trim,
                upper,
                name,
            },
            format,
        ),
        Action::Calculate {
            path,
            kind,
            column,
            order_by,
            descending,
            groups,
            name,
            extras,
        } => calculate::run(
            path,
            calculate::Options {
                kind,
                column,
                order_by,
                descending,
                groups,
                name,
                extras,
            },
            format,
        ),
        Action::Classify {
            path,
            question,
            columns,
            categories,
            levels,
            name,
        } => classify::run(
            path,
            classify::Options {
                question,
                columns,
                categories,
                levels,
                name,
            },
            format,
        ),
        Action::Funnel {
            path,
            who,
            event,
            when,
            steps,
            within_days,
        } => funnel::run(
            path,
            funnel::Options {
                who,
                event,
                when,
                steps,
                within_days,
            },
            format,
        ),
        Action::Cohort {
            path,
            who,
            when,
            period,
            show,
            sum,
        } => cohort::run(
            path,
            cohort::Options {
                who,
                when,
                period,
                show,
                sum,
            },
            format,
        ),
        Action::Outliers {
            path,
            method,
            cols,
            k,
            order,
            window,
            same_weekday,
        } => outliers::run(
            path,
            outliers::Options {
                method,
                cols,
                k,
                order,
                window,
                same_weekday,
            },
            format,
        ),
        Action::DetectPii { path, sample_rows } => pii::run(path, sample_rows, format),
        Action::Resample { path, spec } => timeseries::run_resample(path, spec, format),
        Action::Rolling { path, spec } => timeseries::run_rolling(path, spec, format),
        Action::Partition {
            path,
            col: Some(col),
            workbook: Some(out),
            max_rows,
            ..
        } => partition::run_workbook(path, col, out, max_rows),
        Action::Partition {
            path,
            col,
            out_dir,
            format: partition_format,
            layout,
            max_rows,
            max_bytes,
            workbook: _,
        } => partition::run(
            path,
            col,
            out_dir,
            partition_format,
            layout,
            max_rows,
            max_bytes,
        ),
        Action::DbQuery { conn, sql, explain } => db::run_query(conn, sql, explain, format),
        Action::ApiFetch { conn, path } => api::run(&conn, path.as_deref(), format),
        Action::ToWorkbook { out, inputs, pivot } => workbook::run(out, inputs, pivot),
        Action::SyncSql {
            path,
            conn,
            table,
            on,
        } => sync_sql::run(path, conn, table, on),
        Action::CloudLs {
            url,
            recursive,
            versions: false,
        } => cloud::ls(url, recursive, format),
        Action::CloudLs {
            url,
            versions: true,
            ..
        } => cloud::ls_versions(url, format),
        Action::CloudGet { url, out, version } => cloud::get(url, out, version),
        Action::CloudPut { file, url } => cloud::put(file, url),
        Action::CloudTransfer {
            from,
            to,
            move_it,
            version: None,
        } => cloud::transfer(from, to, move_it),
        Action::CloudTransfer {
            from,
            to,
            version: Some(id),
            ..
        } => cloud::copy_version(from, to, id),
        Action::CloudDelete { url, recursive } => cloud::delete(url, recursive),
        Action::ListConnections => cloud::list_connections(format),
        Action::AddConnection {
            spec,
            secret_env,
            hmac_env,
        } => connections::add(spec, secret_env, hmac_env),
        Action::RemoveConnection(name) => connections::remove(name),
        Action::ListLibraries => libraries::list(format),
        Action::DownloadOcrModels => download_ocr_models::run(),
        Action::AddLibrary(spec) => libraries::add(spec),
        Action::RemoveLibrary(name) => libraries::remove(name),
        Action::TestLibrary(name) => libraries::test(name),
        Action::DbTables { conn, catalog } => db::run_tables(conn, catalog, format),
        Action::DbOverview {
            places,
            yes,
            columns,
        } => db_overview::run(places, yes, columns, format),
        Action::SearchSources { find, places } => search_sources::run(find, places, format),
        Action::PiiMap { sample, places } => pii_map::run(sample, places, format),
        Action::DbWrite {
            conn,
            catalog,
            target,
            mode,
            file,
        } => db::run_write(conn, catalog, target, mode, file),
        Action::DbCopy {
            conn,
            catalog,
            source,
            target_conn,
            target,
            target_catalog,
            mode,
        } => db::run_copy(
            conn,
            catalog,
            source,
            target_conn,
            target,
            target_catalog,
            mode,
        ),
        Action::FuzzyJoin(args) => fuzzy_join::run(*args, format),
        Action::Relationships { dir, recursive } => relationships::run(dir, recursive, format),
        Action::Report {
            out,
            path,
            table,
            sample,
            sections,
        } => report::run(out, path, table, sample, sections),
        Action::ValidateSchema { .. } => unreachable!("handled above"),
        Action::SchemaDrift { .. } => unreachable!("handled above"),
        Action::DriftReport { .. } => unreachable!("handled above"),
        Action::Check { .. } => unreachable!("handled above"),
        Action::CompareFolders { .. } => unreachable!("handled above"),
        Action::Harmonise { .. } => unreachable!("handled above"),
        Action::BatchConvert { .. } => unreachable!("handled above"),
        Action::DbExport { .. } => unreachable!("handled above"),
        Action::Completions(shell) => completions::run(shell),
        Action::Mcp => {
            eprintln!("error: --mcp must be dispatched from main, not via cli::dispatch");
            return ExitCode::FAILURE;
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // `{:#}`, not `{}`: anyhow's plain Display prints only the
            // outermost context, so a failed DB write said "creating the
            // target table" and nothing about why the server refused it.
            say_error(&e);
            ExitCode::FAILURE
        }
    }
}

/// Helper used by every reading action: resolve a path to a reader and
/// load the table. Centralises the "no reader available" error message
/// so every action surfaces consistent wording. Transparently decompresses
/// `.gz` / `.zst` inputs.
/// Split a comma-separated column list, trimming each name and dropping
/// empties, so `--value-cols "a, b,"` reads as `["a", "b"]`.
pub(super) fn split_cols(s: &str) -> Vec<String> {
    s.split(',')
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
        .collect()
}

/// Read one table for a CLI action.
///
/// A cloud URL (`s3://`, `az://`, `gs://`) is downloaded to a temp file first
/// and then read as usual, so every action taking a FILE takes a cloud object
/// too without a flag of its own. The settings load happens inside the branch:
/// a local read must not pay for it.
/// Buffer stdin into a temp file.
///
/// Every reader needs `Seek` (a Parquet footer is at the end, a CSV sniff
/// rewinds), so a pipe cannot be streamed straight through. The temp file is
/// the honest cost of supporting `-`.
fn stdin_to_temp() -> anyhow::Result<std::path::PathBuf> {
    use anyhow::Context;
    use std::io::{Read, Write};

    let mut buf = Vec::new();
    std::io::stdin()
        .lock()
        .read_to_end(&mut buf)
        .context("reading stdin")?;
    if buf.is_empty() {
        anyhow::bail!("stdin was empty; `-` expects data on the pipe");
    }
    let mut tmp = tempfile::Builder::new()
        .prefix("octa-stdin-")
        .tempfile()
        .context("creating a temp file for stdin")?;
    tmp.write_all(&buf).context("buffering stdin")?;
    let path = tmp.path().to_path_buf();
    let _ = tmp.keep();
    Ok(path)
}

/// Read a table from `-` (stdin), a URL, or a path.
pub(crate) fn read_table(path: &std::path::Path) -> anyhow::Result<octa::data::DataTable> {
    read_one(path, None)
}

/// Read `path`, or one `table` of a multi-table file, with this run's
/// decompression cap: stdin (`-`), a web address and a cloud object as
/// [`read_table`] reads them, for the actions that take `--table`.
pub(crate) fn read_one(
    path: &std::path::Path,
    table: Option<&str>,
) -> anyhow::Result<octa::data::DataTable> {
    if path.as_os_str() == "-" {
        let tmp = stdin_to_temp()?;
        // A pipe has no name, so the format has to come from the bytes.
        let name = octa::formats::sniff::sniff_format(&tmp).ok_or_else(|| {
            anyhow::anyhow!(
                "cannot tell what format the piped data is; sniffing recognises \
                 Parquet, Arrow, Avro, JSON, JSON Lines, CSV and TSV"
            )
        })?;
        let registry = octa::formats::FormatRegistry::new();
        let reader = registry
            .reader_by_name(name)
            .ok_or_else(|| anyhow::anyhow!("no reader named {name}"))?;
        let read = match table {
            Some(name) => reader.read_table(&tmp, name)?,
            None => reader.read_file(&tmp)?,
        };
        octa::formats::partial_reads::note(path, &read);
        return Ok(read);
    }
    let as_str = path.to_string_lossy();
    // The plainest URL of all: no credentials, no provider, just a download.
    // Checked before the cloud branch because the schemes are disjoint and
    // this one needs no settings load.
    if octa::cloud::is_http_url(&as_str) {
        let fetched =
            octa::cloud::fetch_http_to_temp(&as_str, octa::cloud::UrlTrust::UserSupplied)?;
        if let Some(final_url) = &fetched.redirected_to {
            // Stderr, so a piped result stays parseable. There is nobody to
            // ask on a command line; the GUI raises a confirmation instead.
            eprintln!("note: {as_str} redirected to {final_url}");
        }
        return octa::formats::read_table_auto(
            &fetched.path,
            table,
            octa::formats::compression::max_decompressed(),
        );
    }
    if octa::cloud::parse_cloud_url(&as_str).is_some() {
        let settings = octa::ui::settings::AppSettings::load();
        let tmp = octa::cloud::fetch_url_to_temp(&as_str, &settings)?;
        return octa::formats::read_table_auto(
            &tmp,
            table,
            octa::formats::compression::max_decompressed(),
        );
    }
    octa::formats::read_table_auto(path, table, octa::formats::compression::max_decompressed())
}
