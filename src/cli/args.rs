//! The clap surface: the `Cli` struct, its long help, the value enums and
//! the shared argument parsers.
//!
//! Split out of `cli/mod.rs`, which had grown to 2,376 lines holding the whole
//! clap surface, the action enum, the detection pass and the dispatcher in one
//! file. Code moved unchanged.

use std::path::PathBuf;

use clap::{Parser, ValueEnum};

use octa::data::schema_export::SchemaTarget;

use super::action::{parse_codec, parse_time_zones};

const AFTER_HELP: &str = "\
Examples:
  GUI (no action flag):
    octa data.parquet                  # open one file in the GUI
    octa a.csv b.json                  # open multiple files (one tab each)

  Schema preview:
    octa --schema data.parquet
    octa -f json --schema data.csv

  First N rows:
    octa --head data.csv               # default 20 rows
    octa --head data.csv -n 5
    octa --head data.parquet -n 100 -f json

  Last N rows / random sample:
    octa --tail data.csv -n 5
    octa --sample data.parquet -n 20 --seed 1

  Format conversion:
    octa --convert in.csv out.parquet
    octa --convert data.json data.xlsx

  SQL query:
    octa --sql sales.parquet -q 'SELECT region, SUM(amount) FROM data \
GROUP BY region'
    octa --sql data.csv -q 'SELECT * FROM data WHERE id > 100 LIMIT 10' -f json
    octa --sql data.csv -q 'DESCRIBE data'
    octa --sql huge.parquet -q 'SELECT count(*) FROM data' --rows all
    octa --head huge.parquet -n 100 --rows 10,000,000

  SQL with multi-table JOIN (extras + ATTACH):
    octa --sql sales.parquet \
         --sql-table customers=customers.csv \
         -q 'SELECT c.name, SUM(d.amount) FROM data d \
JOIN customers c ON d.cid = c.cid GROUP BY c.name'
    octa --sql sales.parquet \
         --sql-attach wh=warehouse.duckdb \
         -q 'SELECT count(*) FROM data d JOIN wh.main.products p \
ON d.cid = p.cid'

  SQL write-back to a DuckDB / SQLite warehouse:
    octa --sql sales.parquet -q 'SELECT region, SUM(amount) AS total \
FROM data GROUP BY region' \
         --sql-write-to analytics.duckdb \
         --sql-write-schema reports \
         --sql-write-table q4_summary
    octa --sql data.csv -q 'SELECT * FROM data WHERE active=1' \
         --sql-write-to users.sqlite --sql-write-table active_users \
         --sql-write-mode replace

  Schema export / codegen:
    octa --export-schema data.parquet -t snowflake
    octa -e data.csv --target pydantic
    octa -e schema.parquet -t databricks

  Schema diff between two files:
    octa --compare-schemas v1.parquet v2.parquet
    octa --compare-schemas a.sqlite b.sqlite --table-a users --table-b users -f json

  Row-level data diff between two files:
    octa --diff v1.csv v2.csv                       # whole-row set diff (default)
    octa --diff v1.csv v2.csv --diff-mode ordered   # positional, cell-level
    octa --diff v1.csv v2.csv --diff-mode join --diff-on id
    octa --diff a.parquet b.parquet -f json

  Validate a file against a JSON Schema (CI-pipeable, exit 1 on drift):
    octa --validate-schema sales.parquet --expect-schema sales.schema.json
    octa --validate-schema data.csv --expect-schema schema.json -f json

  One-shot file snapshot (format + size + schema + preview):
    octa --describe data.parquet
    octa --describe data.csv --sample-rows 10 -f json
    octa --describe users.sqlite --table customers

  Find unique columns / primary-key candidates:
    octa --unique-columns users.csv
    octa --unique-columns sales.parquet --max-combo 2 -f json

  Anonymise / mask columns for sharing:
    octa --anonymize spec.json data.csv
    octa --anonymize spec.json data.parquet -f json
    octa --pseudonymize name,email data.csv --key-file key.csv.zip --password-env KEY_PW
    octa --restore-values name,email back.csv --key-file key.csv.zip --password-env KEY_PW

  Union (vertical stack of multiple files):
    octa --union jan.csv --union-file feb.csv --union-file mar.csv
    octa --union a.parquet --union-file b.parquet --union-drop internal_id
    octa --union a.csv --union-file b.csv --union-cast amount=Float64 -f json

  Batch conversion (many files, one target format):
    octa --batch-convert --to parquet --out-dir ./out a.csv b.csv c.csv
    octa --batch-convert --to json --out-dir ./out --overwrite data/*.csv
    octa --db warehouse --db-export sales --out-dir ./dump --to parquet

  Time buckets (resample) and rolling windows:
    octa --resample day --interval month --value-cols amount sales.csv
    octa --resample ts --interval week --agg mean --value-cols amount,qty \\
         --group-by region sales.parquet
    octa --rolling amount --order-by day --window 7 --agg mean sales.csv
    octa --rolling amount --order-by day --window 7 \\
         --partition-by-cols region sales.csv

  MCP server (stdio):
    octa --mcp                         # serve MCP over stdin/stdout

Notes:
  * The file is registered with DuckDB as a table named `data` in --sql.
  * --convert writes the output via FormatRegistry; read-only target
    formats (SAS, R datasets, HDF5, MATLAB, NetCDF) are rejected with a clear
    error.
  * --export-schema / -e renders FILE's column list as SQL DDL (Postgres,
    MySQL, SQLite, Databricks, Snowflake, MS SQL Server), a Pydantic v2 model, a
    TypeScript interface, JSON Schema, or a Rust struct; pick the target
    with -t / --target (default postgres). Output goes to stdout.
  * --format / -f governs stdout for every action that prints a table.
  * --compare-schemas reads only the column metadata from both files,
    so no row data is touched. The output is a four-column table:
    status / column / type_a / type_b. `status` is one of `common`,
    `only_in_a`, `only_in_b`, `type_mismatch`.
  * --diff compares two files. --diff-mode picks the strategy:
      set     (default) whole-row membership; prints rows unique to each
              side tagged `only_in_a` / `only_in_b`.
      ordered positional row-by-row; prints unique trailing rows plus
              paired `changed_a` / `changed_b` rows (with a
              `changed_columns` column naming the differing fields).
      join    matches rows on --diff-on KEY[,KEY...] and prints
              added / removed / changed rows.
    A summary line (per-mode counts) is written to stderr. For set and
    ordered the files should share the same column order; join matches
    columns by name.
  * --validate-schema checks FILE's columns against the JSON Schema in
    --expect-schema. Exit code is 0 when every column matches by name
    and type, 1 otherwise. JSON Schema `type` values the parser can't
    recognise default to `Utf8` and are reported on stderr.
  * --describe is the one-call orientation snapshot. The TSV / CSV
    output is a vertical `field / value` table; `-f json` returns the
    same data as a structured JSON object (mirrors the MCP shape).
  * --unique-columns reports per-column distinct counts + uniqueness;
    `is_unique` is true only when no nulls AND every value distinct.
    Use --max-combo to also test column pairs / triples.
  * --union stacks two or more files vertically into one output table.
    Positional FILE is the first source; add further sources with
    --union-file (repeatable). Schemas are reconciled automatically:
    columns present in only some sources are filled with null; differing
    numeric types are widened (all int -> Int64; int + float -> Float64;
    anything else -> Utf8 text). --union-drop COL excludes a column
    entirely; --union-cast COL=TYPE overrides the resolved Arrow type for
    a column. A summary line (source count, output columns, output rows)
    goes to stderr; the result table goes to stdout in --format.
  * Database connections (saved in Settings -> Databases; secrets stay in
    the system keyring):
      octa --db-tables --db warehouse
      octa --db-query \"SELECT * FROM public.users LIMIT 10\" --db warehouse
      octa --db-write-table staging.users --db warehouse users.parquet
      octa --db-write-table shop.items --db warehouse items.csv --db-write-mode update --db-key id
    Queries run on the server in its native SQL dialect (PostgreSQL,
    MySQL/MariaDB, SQL Server). Mutations and --db-write-table are refused
    unless the connection's \"Allow writes\" switch is on.
  * --mcp starts an MCP (Model Context Protocol) server on stdio. Tools,
    among others (docs: MCP server > Tools):
    read_table, tail, sample, schema, list_tables, count_rows, run_sql,
    convert, export_schema, profile, find_duplicates, fuzzy_duplicates,
    value_frequency, search, compare_schemas, diff_tables, union_tables,
    validate_against_schema, describe_file, unique_columns, pivot,
    correlation, grep_files, list_objects, write_table, edit_table,
    transform_columns, anonymize, pseudonymize, restore_values,
    list_db_connections, list_db_tables, query_db, write_db_table,
    copy_db_table. The file-writing tools (convert, write_table, edit_table,
    transform_columns, anonymize, pseudonymize, restore_values) and the database
    write tools (write_db_table, copy_db_table) are dropped under
    --mcp-read-only. Read tools also accept cloud URLs (s3://, az://, gs://)
    in their `path`, and `list_objects` browses a bucket; both use ambient
    cloud credentials. Default row + cell caps come from Settings -> MCP.
  * Action flags are mutually exclusive - pick one. Without any, Octa
    launches its GUI.
  * --rows overrides the initial-load row cap for this invocation
    (default 2,000,000). Pass `all` to load every row. Useful for
    --sql / --head / --convert against very large Parquet/CSV files.
";

/// Footer under the plain `--help` flag list: where to find the rest, rather
/// than the rest itself.
const SHORT_AFTER_HELP: &str = "\
Action flags are mutually exclusive - pick one. Without any, Octa launches
its GUI with the files you passed.

  octa --help-all    worked examples for every action
  man octa           the manual page
  https://thorstenfoltz.github.io/octa/    full documentation
";

/// Top-level CLI. Action flags (`--schema`, `--head`, `--convert`, `--sql`)
/// share a mutually-exclusive group; positional `FILES` are forwarded to
/// the GUI only when no action flag is set.
#[derive(Parser, Debug)]
#[command(
    name = "octa",
    version,
    about = "Multi-format data viewer and editor",
    long_about = "Octa is a desktop data viewer with an interactive GUI and a \
                  small CLI surface. Without any action flag it launches the GUI \
                  with whatever files you pass; with one of the action flags it \
                  runs that action and exits.",
    // `--help` stays a flag list. The ~160 lines of worked examples are the
    // long help, behind `--help-all`, because printing them by default buried
    // the flag list under something the size of the man page.
    after_help = SHORT_AFTER_HELP,
    after_long_help = AFTER_HELP,
    disable_help_flag = true
)]
pub struct Cli {
    /// Print column schema (name + data type) for FILE to stdout.
    #[arg(long, value_name = "FILE", group = "action")]
    pub schema: Option<PathBuf>,

    /// Print the first N rows of FILE (default 20, override with -n / --lines).
    #[arg(long, value_name = "FILE", group = "action")]
    pub head: Option<PathBuf>,

    /// Sort the rows of --head or --convert by these columns, first key first
    /// (comma-separated or repeated). Sorts the rows that were read: add
    /// --rows all to sort a whole large file.
    #[arg(long = "sort-by", value_name = "COLS", value_delimiter = ',')]
    pub sort_by: Vec<String>,

    /// The --sort-by columns that sort high to low.
    #[arg(long = "sort-desc", value_name = "COLS", value_delimiter = ',')]
    pub sort_desc: Vec<String>,

    /// Sort text naturally (file2 before file10) instead of letter by letter.
    #[arg(long = "natural")]
    pub natural: bool,

    /// Print the last N rows of FILE (default 20, override with -n / --lines).
    #[arg(long, value_name = "FILE", group = "action")]
    pub tail: Option<PathBuf>,

    /// Print a random N-row sample of FILE (default 20, override with -n / --lines).
    ///
    /// Reproducible for a given --seed.
    #[arg(long, value_name = "FILE", group = "action")]
    pub sample: Option<PathBuf>,

    /// Convert IN to OUT. Format inferred from each path's extension.
    ///
    /// The output format must be writable.
    #[arg(
        long,
        value_names = ["IN", "OUT"],
        num_args = 2,
        group = "action",
    )]
    pub convert: Vec<PathBuf>,

    /// Run a SQL query against FILE and your saved libraries.
    ///
    /// Combine with -q / --query. The file is exposed to DuckDB as a table called
    /// `data`; FILE may be left out when the query reads only libraries.
    /// Additional tables can be loaded via --sql-table / --sql-attach for
    /// cross-format JOINs; the SELECT result can be written back to a DuckDB or
    /// SQLite file via --sql-write-to.
    #[arg(long, value_name = "FILE", group = "action", num_args = 0..=1)]
    pub sql: Option<Option<PathBuf>>,

    /// Register an extra table in the SQL workspace as `NAME=PATH`.
    ///
    /// Repeatable. The file is loaded via the format registry and exposed in
    /// queries as `NAME`. For multi-table sources, use --sql-attach instead so
    /// every inner table is reachable as `alias.schema.tbl`.
    #[arg(long = "sql-table", value_name = "NAME=PATH")]
    pub sql_table: Vec<String>,

    /// ATTACH a DuckDB or SQLite database to the SQL workspace as `ALIAS=PATH`.
    ///
    /// Repeatable. After attachment every table inside the file is queryable as
    /// `alias.schema.tbl` (DuckDB) or `alias.tbl` (SQLite via the DuckDB sqlite
    /// extension when present, else per-table fallback).
    #[arg(long = "sql-attach", value_name = "ALIAS=PATH")]
    pub sql_attach: Vec<String>,

    /// Write the SELECT result to this DuckDB or SQLite file.
    ///
    /// Requires --sql-write-table; --sql-write-schema and --sql-write-mode are
    /// optional. The file is created if missing (DuckDB / SQLite both support
    /// this natively).
    #[arg(long = "sql-write-to", value_name = "PATH")]
    pub sql_write_to: Option<PathBuf>,

    /// Target table name for --sql-write-to.
    #[arg(long = "sql-write-table", value_name = "TABLE")]
    pub sql_write_table: Option<String>,

    /// Target schema for --sql-write-to.
    ///
    /// DuckDB-only; ignored (and must be `main` or unset) for SQLite. Defaults to
    /// `main`.
    #[arg(long = "sql-write-schema", value_name = "SCHEMA")]
    pub sql_write_schema: Option<String>,

    /// Write mode for --sql-write-to.
    ///
    /// create (default) errors if the target table exists, replace drops and
    /// recreates it, append INSERTs into the existing one.
    #[arg(long = "sql-write-mode", value_enum, default_value_t = SqlWriteModeArg::Create)]
    pub sql_write_mode: SqlWriteModeArg,

    /// Render FILE's column schema as SQL DDL / a model / a struct and print it to stdout.
    ///
    /// Pick the dialect with -t / --target.
    #[arg(
        short = 'e',
        long = "export-schema",
        value_name = "FILE",
        group = "action"
    )]
    pub export_schema: Option<PathBuf>,

    /// Diff the column schemas of two files.
    ///
    /// Prints a four-column table (status / column / type_a / type_b) where
    /// `status` is one of `common`, `only_in_a`, `only_in_b`, `type_mismatch`.
    #[arg(
        long = "compare-schemas",
        value_names = ["FILE_A", "FILE_B"],
        num_args = 2,
        group = "action"
    )]
    pub compare_schemas: Vec<PathBuf>,

    /// Compare the distributions of two columns.
    ///
    /// Numeric columns are compared with a two-sample Kolmogorov-Smirnov test,
    /// anything else as categories with a chi-square test. Prints a
    /// plain-language headline in front of the statistic. Pass
    /// `--dist-file-b` to compare against a second file, or leave it off to
    /// compare two columns of the same one.
    #[arg(long = "compare-distributions", value_name = "FILE", group = "action")]
    pub compare_distributions: Option<PathBuf>,

    /// Column to compare, for `--compare-distributions`.
    #[arg(long = "dist-column", value_name = "COL")]
    pub dist_column: Option<String>,

    /// Second file for `--compare-distributions`. Omit to use the first.
    #[arg(long = "dist-file-b", value_name = "FILE")]
    pub dist_file_b: Option<PathBuf>,

    /// Second column for `--compare-distributions`. Defaults to `--dist-column`.
    #[arg(long = "dist-column-b", value_name = "COL")]
    pub dist_column_b: Option<String>,

    /// List child rows whose foreign key has no parent.
    ///
    /// The argument is the PARENT file. Exits 1 when orphans exist, so it
    /// works as a CI gate. A null key is not an orphan: in every relational
    /// database it means "no parent".
    #[arg(long = "check-references", value_name = "PARENT", group = "action")]
    pub check_references: Option<PathBuf>,

    /// The parent's key column, for `--check-references`.
    #[arg(long = "parent-column", value_name = "COL")]
    pub parent_column: Option<String>,

    /// The child file, for `--check-references`. Omit for a self-reference.
    #[arg(long = "child-file", value_name = "FILE")]
    pub child_file: Option<PathBuf>,

    /// The child's foreign-key column, for `--check-references`.
    #[arg(long = "child-column", value_name = "COL")]
    pub child_column: Option<String>,

    /// Replay a saved recipe (`.ocp`, made in the GUI) on FILE.
    ///
    /// Every step runs by column name. Output goes to stdout in the `-f`
    /// format, or to `--recipe-out`. When any step cannot run, nothing is
    /// written, the skipped steps are listed on stderr and the exit code is 1.
    #[arg(
        long = "recipe",
        value_names = ["RECIPE", "FILE"],
        num_args = 2,
        group = "action"
    )]
    pub recipe: Vec<PathBuf>,

    /// Write the `--recipe` result to this file instead of stdout.
    #[arg(long = "recipe-out", value_name = "FILE")]
    pub recipe_out: Option<PathBuf>,

    /// Merge two or more versions of a table.
    ///
    /// Rows are matched by `--merge-key` (by position without one). With
    /// `--merge-original`, a change made in one version is taken and only
    /// different changes to the same cell conflict; without it, every cell
    /// where the versions differ conflicts. Exits 1 and writes nothing while
    /// conflicts remain, printing them on stdout, which is what a git merge
    /// driver needs. Resolve them in the GUI or with `--merge-prefer`.
    #[arg(long = "merge", value_name = "FILE", num_args = 1.., group = "action")]
    pub merge: Vec<PathBuf>,

    /// The original the `--merge` versions were edited from. Optional.
    #[arg(long = "merge-original", value_name = "FILE")]
    pub merge_original: Option<PathBuf>,

    /// Key column(s) for `--merge` (comma-separated or repeated).
    #[arg(long = "merge-key", value_name = "COLS", value_delimiter = ',')]
    pub merge_key: Vec<String>,

    /// Settle the `--merge` conflicts in favour of version N (1 = the first
    /// file given to `--merge`). One about a row or column that version does
    /// not have stays open.
    #[arg(long = "merge-prefer", value_name = "N")]
    pub merge_prefer: Option<usize>,

    /// Write the `--merge` result to this file instead of stdout.
    #[arg(long = "merge-out", value_name = "FILE")]
    pub merge_out: Option<PathBuf>,

    /// Rows whose time spans overlap inside a lane (two bookings of one room).
    ///
    /// Prints one row per overlapping pair and **exits 1 when any is found**.
    /// Without `--overlaps-start` / `--overlaps-end` the first two date
    /// columns are used.
    #[arg(long = "overlaps", value_name = "FILE", group = "action")]
    pub overlaps: Option<PathBuf>,

    /// Start column for `--overlaps`.
    #[arg(long = "overlaps-start", value_name = "COL")]
    pub overlaps_start: Option<String>,

    /// End column for `--overlaps` (none: every row is a point).
    #[arg(long = "overlaps-end", value_name = "COL")]
    pub overlaps_end: Option<String>,

    /// Lane column for `--overlaps`: overlaps are only looked for among rows
    /// with the same value (a room, a person).
    #[arg(long = "overlaps-lane", value_name = "COL")]
    pub overlaps_lane: Option<String>,

    /// Label column for `--overlaps`, shown beside each row of a pair.
    #[arg(long = "overlaps-label", value_name = "COL")]
    pub overlaps_label: Option<String>,

    /// What a column's values look like: digits become 9, capitals A, other
    /// letters a, and a run of letters of one kind is written once (`Aa Aa`).
    /// One row per shape with its count and an example.
    #[arg(long = "shapes", value_name = "FILE", group = "action")]
    pub shapes: Option<PathBuf>,

    /// Column for `--shapes`.
    #[arg(long = "shapes-column", value_name = "COL")]
    pub shapes_column: Option<String>,

    /// `--shapes` letter by letter (`Aaaa Aaaaaaa`) instead of by word.
    #[arg(long = "shapes-exact")]
    pub shapes_exact: bool,

    /// Hidden lookup tables: columns that always follow another column (a
    /// customer's name and city following its ID). One row per key and
    /// following column, with how consistently it follows.
    #[arg(long = "lookups", value_name = "FILE", group = "action")]
    pub lookups: Option<PathBuf>,

    /// Minimum share of rows that must follow the key, 0 to 1. Default 0.95.
    #[arg(long = "lookups-min", value_name = "N")]
    pub lookups_min: Option<f64>,

    /// The commits that changed one cell of a file in a Git repository,
    /// newest first. Needs `--history-column` and either `--history-key` +
    /// `--history-value` or `--history-row`.
    #[arg(long = "cell-history", value_name = "FILE", group = "action")]
    pub cell_history: Option<PathBuf>,

    /// Column of the cell for `--cell-history`.
    #[arg(long = "history-column", value_name = "COL")]
    pub history_column: Option<String>,

    /// Key column(s) that identify the row for `--cell-history`,
    /// comma-separated. Followed through re-sorts.
    #[arg(long = "history-key", value_name = "COLS", value_delimiter = ',')]
    pub history_key: Vec<String>,

    /// The row's value in each `--history-key` column, comma-separated.
    #[arg(long = "history-value", value_name = "VALUES", value_delimiter = ',')]
    pub history_value: Vec<String>,

    /// 1-based row number for `--cell-history`, when there is no key.
    #[arg(long = "history-row", value_name = "N")]
    pub history_row: Option<usize>,

    /// How many commits `--cell-history` reads, newest first.
    #[arg(long = "history-depth", value_name = "N", default_value_t = 50)]
    pub history_depth: usize,

    /// Join by location: each point of FILE gets the columns of the layer
    /// polygon it lies in, or of the nearest layer point with its distance.
    /// Needs at least one `--spatial-layer`.
    #[arg(long = "spatial-join", value_name = "FILE", group = "action")]
    pub spatial_join: Option<PathBuf>,

    /// A table to join against for `--spatial-join`. Repeat for several.
    #[arg(long = "spatial-layer", value_name = "FILE")]
    pub spatial_layer: Vec<PathBuf>,

    /// `inside` (the polygon each point lies in) or `nearest` (the closest
    /// point, with its distance in km).
    #[arg(long = "spatial-op", value_name = "OP", value_parser = ["inside", "nearest"], default_value = "inside")]
    pub spatial_op: String,

    /// With `--spatial-op nearest`: points farther than this many km stay
    /// empty.
    #[arg(long = "within-km", value_name = "N")]
    pub within_km: Option<f64>,

    /// Forecast one column over time (Holt-Winters, with 80% and 95%
    /// ranges). Needs `--forecast-x` and `--forecast-y`.
    #[arg(long = "forecast", value_name = "FILE", group = "action")]
    pub forecast: Option<PathBuf>,

    /// Time column for `--forecast`: dates, date-times or numbers, evenly
    /// spaced.
    #[arg(long = "forecast-x", value_name = "COL")]
    pub forecast_x: Option<String>,

    /// Column of numbers to forecast.
    #[arg(long = "forecast-y", value_name = "COL")]
    pub forecast_y: Option<String>,

    /// How many periods ahead to forecast.
    #[arg(long = "forecast-periods", value_name = "N", default_value_t = 12)]
    pub forecast_periods: usize,

    /// Season length in points; without it the season is read from the
    /// spacing (12 for monthly data, 7 for daily, ...).
    #[arg(long = "forecast-season", value_name = "N")]
    pub forecast_season: Option<usize>,

    /// Split one column over time into trend, repeating pattern and rest,
    /// to tell a real spike from one that comes every season. Needs
    /// `--seasonality-x` and `--seasonality-y`.
    #[arg(long = "seasonality", value_name = "FILE", group = "action")]
    pub seasonality: Option<PathBuf>,

    /// Time column for `--seasonality`: dates, date-times or numbers, evenly
    /// spaced.
    #[arg(long = "seasonality-x", value_name = "COL")]
    pub seasonality_x: Option<String>,

    /// Column of numbers to split.
    #[arg(long = "seasonality-y", value_name = "COL")]
    pub seasonality_y: Option<String>,

    /// Season length in points; without it the season is read from the
    /// spacing (12 for monthly data, 7 for daily, ...).
    #[arg(long = "seasonality-season", value_name = "N")]
    pub seasonality_season: Option<usize>,

    /// Customer segments (RFM): mark every customer 1 to 5 for how
    /// recently, how often and how much they bought, and name the segment.
    /// Needs `--rfm-customer`, `--rfm-date` and `--rfm-amount`.
    #[arg(long = "rfm", value_name = "FILE", group = "action")]
    pub rfm: Option<PathBuf>,

    /// The column naming a customer, for `--rfm`.
    #[arg(long = "rfm-customer", value_name = "COL")]
    pub rfm_customer: Option<String>,

    /// The date or timestamp of each purchase, for `--rfm`.
    #[arg(long = "rfm-date", value_name = "COL")]
    pub rfm_date: Option<String>,

    /// What each row was worth, for `--rfm`.
    #[arg(long = "rfm-amount", value_name = "COL")]
    pub rfm_amount: Option<String>,

    /// Rows with the same value here are one order; a row without one is its
    /// own. Without the flag every row is an order.
    #[arg(long = "rfm-order", value_name = "COL")]
    pub rfm_order: Option<String>,

    /// The day the segments are made for; later purchases are left out.
    /// Default: the latest date in the data.
    #[arg(long = "rfm-as-of", value_name = "DATE")]
    pub rfm_as_of: Option<String>,

    /// Segment names: seven plain ones (default), eleven marketing ones, or
    /// none.
    #[arg(long = "rfm-names", value_name = "seven|eleven|none")]
    pub rfm_names: Option<String>,

    /// Number bands: add a column of bands (`18-34`, `65+`) right after
    /// `--bands-column`, or with `--bands-back` read bands back into
    /// numbers, and print the table. Never modifies FILE.
    #[arg(long = "bands", value_name = "FILE", group = "action")]
    pub bands: Option<PathBuf>,

    /// The column to band, or to read back, for `--bands`.
    #[arg(long = "bands-column", value_name = "COL")]
    pub bands_column: Option<String>,

    /// How to cut: equal widths (default), equal counts, or the edges of
    /// `--bands-edges`.
    #[arg(long = "bands-by", value_name = "width|count|edges")]
    pub bands_by: Option<String>,

    /// How many bands for `--bands-by width` or `count`. Default 5.
    #[arg(long = "bands-count", value_name = "N")]
    pub bands_count: Option<usize>,

    /// Where bands start, comma-separated (`18,35,65`); semicolons when the
    /// numbers have decimal commas. Implies `--bands-by edges`.
    #[arg(long = "bands-edges", value_name = "LIST")]
    pub bands_edges: Option<String>,

    /// Read band labels back into numbers instead: the middle, the lower or
    /// the upper end of each band.
    #[arg(long = "bands-back", value_name = "middle|lower|upper")]
    pub bands_back: Option<String>,

    /// Convert units: add `--convert-column` in the unit of `--to-unit`
    /// right after it, and print the table. Without `--from-unit` or
    /// `--from-unit-column`, each cell names its own unit (`12 kg`). Never
    /// modifies FILE.
    #[arg(long = "convert-units", value_name = "FILE", group = "action")]
    pub convert_units: Option<PathBuf>,

    /// The column holding the values, for `--convert-units`.
    #[arg(long = "convert-column", value_name = "COL")]
    pub convert_column: Option<String>,

    /// The unit to convert into, by symbol or name (`lb`, `pounds`).
    #[arg(long = "to-unit", value_name = "UNIT")]
    pub to_unit: Option<String>,

    /// The unit every value is in, when the cells hold bare numbers. A cell
    /// naming its own unit keeps it.
    #[arg(long = "from-unit", value_name = "UNIT")]
    pub from_unit: Option<String>,

    /// A column naming the unit of each row.
    #[arg(long = "from-unit-column", value_name = "COL")]
    pub from_unit_column: Option<String>,

    /// SEPA credit transfer: write the rows of FILE as payments into a
    /// pain.001 file for online banking. Every row is checked first; with
    /// any problem nothing is written and each is listed with its row.
    #[arg(long = "sepa", value_name = "FILE", group = "action")]
    pub sepa: Option<PathBuf>,

    /// Where `--sepa` writes the file.
    #[arg(long = "sepa-out", value_name = "OUT")]
    pub sepa_out: Option<PathBuf>,

    /// The column with each payee's name.
    #[arg(long = "sepa-name", value_name = "COL")]
    pub sepa_name: Option<String>,

    /// The column with each payee's IBAN.
    #[arg(long = "sepa-iban", value_name = "COL")]
    pub sepa_iban: Option<String>,

    /// The column with each amount, in euros.
    #[arg(long = "sepa-amount", value_name = "COL")]
    pub sepa_amount: Option<String>,

    /// The column with each payee's BIC, when the bank wants one.
    #[arg(long = "sepa-bic", value_name = "COL")]
    pub sepa_bic: Option<String>,

    /// The column with each payment's reference (up to 140 characters).
    #[arg(
        long = "sepa-reference",
        value_name = "COL",
        conflicts_with = "sepa_reference_text"
    )]
    pub sepa_reference: Option<String>,

    /// One reference for every payment, instead of `--sepa-reference`.
    #[arg(long = "sepa-reference-text", value_name = "TEXT")]
    pub sepa_reference_text: Option<String>,

    /// The column with each payment's end-to-end ID (up to 35 characters).
    #[arg(long = "sepa-end-to-end", value_name = "COL")]
    pub sepa_end_to_end: Option<String>,

    /// The account holder the money leaves, for `--sepa`.
    #[arg(long = "debtor-name", value_name = "TEXT")]
    pub debtor_name: Option<String>,

    /// The IBAN the money leaves.
    #[arg(long = "debtor-iban", value_name = "IBAN")]
    pub debtor_iban: Option<String>,

    /// The BIC of the paying bank, when it wants one.
    #[arg(long = "debtor-bic", value_name = "BIC")]
    pub debtor_bic: Option<String>,

    /// The execution date, `YYYY-MM-DD`. Default today.
    #[arg(long = "sepa-date", value_name = "DATE")]
    pub sepa_date: Option<String>,

    /// `09` (default, pain.001.001.09) or `03` for banks still on
    /// pain.001.001.03.
    #[arg(long = "sepa-version", value_name = "09|03")]
    pub sepa_version: Option<String>,

    /// Reference data: convert currency at the row's date
    /// (`--ref-mode currency`), adjust amounts for inflation
    /// (`inflation`), or look up places and region keys (`places`). Uses
    /// data downloaded on request; each source must be switched on in
    /// Settings > Online data (or `settings.toml`, `[reference.<id>]`).
    #[arg(long = "reference", value_name = "FILE", group = "action")]
    pub reference: Option<PathBuf>,
    /// `currency`, `inflation` or `places`, for `--reference`.
    #[arg(long = "ref-mode", value_name = "currency|inflation|places")]
    pub ref_mode: Option<String>,
    /// The amount column (currency, inflation).
    #[arg(long = "ref-amount", value_name = "COL")]
    pub ref_amount: Option<String>,
    /// The amount's currency: a column of codes, or one code.
    #[arg(long = "ref-from", value_name = "COL|CODE")]
    pub ref_from: Option<String>,
    /// The currency to convert to.
    #[arg(long = "ref-to", value_name = "CODE")]
    pub ref_to: Option<String>,
    /// The date column; `latest` for the newest rate (currency only). For
    /// inflation also one date or month (YYYY-MM) for every row.
    #[arg(long = "ref-date", value_name = "COL|DATE|latest")]
    pub ref_date: Option<String>,
    /// The country: a column, or one ISO code (`XM` = euro area for inflation).
    #[arg(long = "ref-country", value_name = "COL|CODE")]
    pub ref_country: Option<String>,
    /// Inflation: the month to express amounts in. Default: the newest month every country has.
    #[arg(long = "ref-target", value_name = "YYYY-MM")]
    pub ref_target: Option<String>,
    /// `usual` (currency default), `none`, or a number of decimals (inflation default 2).
    #[arg(long = "ref-round", value_name = "usual|none|N")]
    pub ref_round: Option<String>,
    /// Currency: the new currency column names the target currency by its
    /// official `code` (default) or its `symbol` (only where the symbol
    /// belongs to that currency alone; otherwise the code).
    #[arg(long = "ref-currency-mark", value_name = "code|symbol")]
    pub ref_currency_mark: Option<String>,
    /// Places: the column holding the key.
    #[arg(long = "ref-key", value_name = "COL")]
    pub ref_key: Option<String>,
    /// Places: what the key is.
    #[arg(long = "ref-key-kind", value_name = "postcode|municipality|kreis|nuts")]
    pub ref_key_kind: Option<String>,
    /// Places: comma-separated outputs (place, region, latitude, longitude,
    /// postcode, municipality, municipality_name, kreis, kreis_name, nuts1,
    /// nuts1_name, nuts2, nuts2_name, nuts3, nuts3_name). Default: all whose
    /// source is switched on.
    #[arg(long = "ref-outputs", value_name = "LIST")]
    pub ref_outputs: Option<String>,
    /// Places: the first match only (alphabetically), not all joined.
    #[arg(long = "ref-first")]
    pub ref_first: bool,

    /// Generate test data: new rows shaped like FILE's (same columns, similar
    /// spread, fake names and IDs, the same share of empty cells).
    ///
    /// Several files are generated together so links between them keep
    /// joining. The plan goes to stderr. Repeatable with `--seed`.
    #[arg(long = "test-data", value_name = "FILE", num_args = 1.., group = "action")]
    pub test_data: Vec<PathBuf>,

    /// Rows to generate per table for `--test-data` (default: as many as the
    /// real table has).
    #[arg(long = "test-data-rows", value_name = "N")]
    pub test_data_rows: Option<usize>,

    /// Where `--test-data` writes: a file for one input, an existing folder
    /// for several. Without it, one table goes to stdout.
    #[arg(long = "test-data-out", value_name = "PATH")]
    pub test_data_out: Option<PathBuf>,

    /// Replace the real values of small category columns with `value_1`,
    /// `value_2`, ... in `--test-data`.
    #[arg(long = "test-data-rename-categories")]
    pub test_data_rename_categories: bool,

    /// Format of the `--merge` inputs and output, for files without an
    /// extension (git's merge driver temp files). An extension (`csv`) or a
    /// file name to take it from (git's `%P`).
    #[arg(long = "merge-format", value_name = "EXT")]
    pub merge_format: Option<String>,

    /// Row-level diff of two files.
    ///
    /// Prints rows present in only one side (`status` = `only_in_a` /
    /// `only_in_b`) plus a shared-row count. Columns are compared positionally,
    /// so the two files should share the same column order for a meaningful
    /// result.
    #[arg(
        long = "diff",
        value_names = ["FILE_A", "FILE_B"],
        // One or two: the B side is a file normally, but `--diff-db` replaces
        // it with a live table, and then a single file is the whole input.
        // `detect_action` enforces which count each form needs.
        num_args = 1..=2,
        group = "action"
    )]
    pub diff: Vec<PathBuf>,

    /// Comparison strategy for `--diff`.
    ///
    /// `set` (default) reports whole rows unique to each side. `ordered` compares
    /// row-by-row in order and reports the differing cells. `join` matches rows
    /// on the `--diff-on` key column(s) and reports added / removed / changed
    /// rows.
    #[arg(long = "diff-mode", value_name = "MODE", default_value = "set")]
    pub diff_mode: String,

    /// Key column(s) for `--diff-mode join` (comma-separated or repeated).
    #[arg(long = "diff-on", value_name = "COLS", value_delimiter = ',')]
    pub diff_on: Vec<String>,

    /// --diff: numbers within this absolute difference count as the same
    /// (ordered and join modes).
    #[arg(long = "diff-tolerance", value_name = "N")]
    pub diff_tolerance: Option<f64>,

    /// --diff: numbers within this percentage of the larger value count as
    /// the same.
    #[arg(long = "diff-tolerance-pct", value_name = "P")]
    pub diff_tolerance_pct: Option<f64>,

    /// --diff: dates and times at most this many seconds apart count as the
    /// same. A date counts as midnight.
    #[arg(long = "diff-time-tolerance", value_name = "SECS")]
    pub diff_time_tolerance: Option<f64>,

    /// --diff: compare text without regard to upper/lower case (join keys too).
    #[arg(long = "diff-ignore-case")]
    pub diff_ignore_case: bool,

    /// --diff: compare text trimmed, runs of spaces as one (join keys too).
    #[arg(long = "diff-ignore-spaces")]
    pub diff_ignore_spaces: bool,

    /// --diff: columns to leave out of the comparison (comma-separated or
    /// repeated). They still appear in the output.
    #[arg(
        long = "diff-ignore-columns",
        value_name = "COLS",
        value_delimiter = ','
    )]
    pub diff_ignore_columns: Vec<String>,

    /// Validate FILE's column schema against a JSON Schema.
    ///
    /// Pair with `--expect-schema SCHEMA.json` to point at the expected schema.
    /// Exit code is 0 on a clean match, 1 otherwise - CI-pipeable.
    #[arg(long = "validate-schema", value_name = "FILE", group = "action")]
    pub validate_schema: Option<PathBuf>,

    /// One-shot orientation snapshot of FILE.
    ///
    /// Prints format, file size, row count, schema, and a sample of rows. Use
    /// `--sample-rows N` to change the preview size (default 5, max 100). The
    /// `--table NAME` flag picks a specific table on multi-table sources.
    #[arg(long = "describe", value_name = "FILE", group = "action")]
    pub describe: Option<PathBuf>,

    /// Find columns (and optional small combinations) whose values are unique across FILE.
    ///
    /// Useful for spotting primary-key candidates. Use `--max-combo N` (default
    /// 1; clamped to [1,3]) to also test pairs / triples.
    #[arg(long = "unique-columns", value_name = "FILE", group = "action")]
    pub unique_columns: Option<PathBuf>,

    /// Anonymise / mask columns of FILE per a JSON SPEC file, printing the sanitised table to stdout (the input file is never modified).
    ///
    /// The spec lists per-column rules (`hash` / `partial_mask` / `redact` /
    /// `fake`) plus an optional shared `salt`; columns are named.
    #[arg(
        long = "anonymize",
        value_names = ["SPEC", "FILE"],
        num_args = 2,
        group = "action"
    )]
    pub anonymize: Vec<PathBuf>,

    /// Swap the values of the named columns of FILE for codes such as
    /// `TDZAFJ-04817` and print the table (the input file is never modified).
    ///
    /// Comma-separated names; all of them share one key, so one value gets one
    /// code everywhere. Needs `--key-file`, where the password-protected key is
    /// written, and `--password-env`. `--restore-values` turns the codes back.
    #[arg(
        long = "pseudonymize",
        value_names = ["COL,COL,...", "FILE"],
        num_args = 2,
        group = "action"
    )]
    pub pseudonymize: Vec<String>,

    /// Turn the codes `--pseudonymize` wrote in the named columns of FILE back
    /// into the real values and print the table.
    ///
    /// Needs `--key-file` and `--password-env`. A cell that holds no code from
    /// this key stays as it is; how many there were goes to stderr.
    #[arg(
        long = "restore-values",
        value_names = ["COL,COL,...", "FILE"],
        num_args = 2,
        group = "action"
    )]
    pub restore_values: Vec<String>,

    /// The key file of `--pseudonymize` and `--restore-values`: a zip protected
    /// with AES-256. An existing one is never overwritten.
    #[arg(long = "key-file", value_name = "PATH")]
    pub key_file: Option<PathBuf>,

    /// With `--pseudonymize`: read the key at `--key-file`, keep its codes and
    /// add new ones for values it does not know yet.
    #[arg(long = "extend-key")]
    pub extend_key: bool,

    /// With `--pseudonymize`: what the codes start with (default `TDZAFJ`).
    /// `--extend-key` keeps the prefix of the key.
    #[arg(long = "prefix", value_name = "TEXT")]
    pub prefix: Option<String>,

    /// Stack two or more tabular files into one output table, reconciling differing schemas.
    ///
    /// Combine with `--union-file` to add further sources; use `--union-drop` to
    /// omit columns and `--union-cast COL=TYPE` to override a column's target
    /// Arrow type.
    #[arg(long, group = "action")]
    pub union: bool,

    /// Additional file(s) to include in the `--union` stack.
    ///
    /// Repeatable. The positional file plus all `--union-file` values form the
    /// full input list (minimum two files total).
    #[arg(long = "union-file", value_name = "FILE")]
    pub union_file: Vec<PathBuf>,

    /// Column name to exclude from the `--union` output. Repeatable.
    #[arg(long = "union-drop", value_name = "COL")]
    pub union_drop: Vec<String>,

    /// Override a column's target Arrow type in the `--union` output.
    ///
    /// Syntax: `COL=TYPE` (e.g. `amount=Float64`). Repeatable.
    #[arg(long = "union-cast", value_name = "COL=TYPE")]
    pub union_cast: Vec<String>,

    /// Join tables on similarity rather than equality.
    #[arg(long = "fuzzy-join", group = "action")]
    pub fuzzy_join: bool,

    /// Additional table to join, repeatable. One per join step.
    #[arg(long = "fuzzy-join-file", value_name = "PATH")]
    pub fuzzy_join_file: Vec<PathBuf>,

    /// Column pair to compare: LEFT=RIGHT. Repeat for several columns; their
    /// scores are averaged.
    #[arg(long = "fuzzy-on", value_name = "LEFT=RIGHT")]
    pub fuzzy_on: Vec<String>,

    /// Similarity measure: edit_ratio, jaro_winkler or token_set.
    #[arg(
        long = "fuzzy-method",
        value_name = "NAME",
        default_value = "edit_ratio"
    )]
    pub fuzzy_method: String,

    /// Match threshold in 0.0..=1.0. Default 0.85.
    #[arg(long = "fuzzy-threshold", value_name = "N", default_value = "0.85")]
    pub fuzzy_threshold: f64,

    /// Exact-match blocking columns: LEFT=RIGHT. Only rows agreeing here are
    /// compared, which is what makes a large join feasible.
    #[arg(long = "fuzzy-block", value_name = "LEFT=RIGHT")]
    pub fuzzy_block: Option<String>,

    /// inner, left, right or full. Default left.
    #[arg(long = "fuzzy-join-type", value_name = "TYPE", default_value = "left")]
    pub fuzzy_join_type: String,

    /// Rows considered per side. Default 20000.
    #[arg(long = "fuzzy-max-rows", value_name = "N", default_value = "20000")]
    pub fuzzy_max_rows: usize,

    /// Write an HTML profiling report for FILE to this path.
    #[arg(long = "report", value_name = "OUT.html", group = "action")]
    pub report: Option<PathBuf>,

    /// Profile a random sample of N rows instead of every row (--report).
    #[arg(long = "report-sample", value_name = "N")]
    pub report_sample: Option<usize>,

    /// Comma-separated report sections: stats, distributions, top_values,
    /// correlation. Default: all four (--report).
    #[arg(long = "report-sections", value_name = "LIST")]
    pub report_sections: Option<String>,

    /// Treat column names differing only in case as one column when unioning.
    /// Off by default: differing case is a real difference to some tools.
    #[arg(long = "union-ignore-case")]
    pub union_ignore_case: bool,

    /// Join two or more tabular files on shared key column(s).
    ///
    /// Combine with `--join-file` to add sources beyond the positional file(s);
    /// use `--join-on` to name the key columns and `--join-type` to pick the join
    /// strategy (default `left`).
    #[arg(long, group = "action")]
    pub join: bool,

    /// Additional file(s) to include in the `--join` operation.
    ///
    /// Repeatable. The positional file(s) plus all `--join-file` values form the
    /// full input list (minimum two files total).
    #[arg(long = "join-file", value_name = "FILE")]
    pub join_file: Vec<PathBuf>,

    /// Key column(s) for `--join`. Comma-separated or repeated. Required.
    #[arg(long = "join-on", value_name = "COL[,COL,...]")]
    pub join_on: Option<String>,

    /// Join strategy for `--join`: `left` (default), `inner`, `right`,
    /// `full`, `semi` (left rows with a partner), `anti` (left rows without
    /// one) or `asof` (the last `--join-on` key matches the nearest earlier
    /// value, e.g. a time).
    #[arg(long = "join-type", value_name = "TYPE")]
    pub join_type: Option<String>,

    /// Remove duplicate rows from FILE.
    ///
    /// By default the whole row is the duplicate key; use `--dedupe-on` to
    /// restrict to named columns.
    #[arg(long, value_name = "FILE", group = "action")]
    pub dedupe: Option<PathBuf>,

    /// Key column(s) for `--dedupe` (comma-separated). Absent = whole row.
    #[arg(long = "dedupe-on", value_name = "COL[,COL,...]")]
    pub dedupe_on: Option<String>,

    /// Which occurrence to keep when deduplicating: `first` (default) or
    /// `last`.
    #[arg(long = "dedupe-keep", value_name = "first|last")]
    pub dedupe_keep: Option<String>,

    /// With `--dedupe`: merge each group of duplicates into one row instead
    /// of dropping all but one. Every column takes its first filled value
    /// unless `--dedupe-rule` says otherwise.
    #[arg(long = "dedupe-merge")]
    pub dedupe_merge: bool,

    /// With `--dedupe-merge`: how one column is filled, COL=RULE. Rules:
    /// first, last, newest, common, largest, smallest, sum, longest, all.
    /// Repeatable.
    #[arg(long = "dedupe-rule", value_name = "COL=RULE")]
    pub dedupe_rule: Vec<String>,

    /// With `--dedupe-merge`: the date or number column that decides which
    /// row is the newest, for the `newest` rule.
    #[arg(long = "dedupe-newest-by", value_name = "COL")]
    pub dedupe_newest_by: Option<String>,

    /// Fill missing/empty cells in one or more columns of FILE.
    ///
    /// Each flag takes a `COL=STRATEGY` pair. Strategies: `mean`, `median`,
    /// `mode`, `ffill`, `bfill`, `const:VALUE`. Repeatable.
    #[arg(long = "impute", value_name = "COL=STRATEGY")]
    pub impute: Vec<String>,

    /// Append a column holding a hash of the named columns of FILE, joined in that order.
    ///
    /// Comma-separated names. Every value is turned into text first, whatever
    /// its type. Tune with `--hash-algo`, `--hash-delimiter`, `--hash-null`,
    /// `--hash-trim`, `--hash-upper` and `--hash-name`.
    #[arg(long = "hash-columns", value_name = "COL,COL,...")]
    pub hash_columns: Option<String>,

    /// Hash algorithm for `--hash-columns`: `md5` (default), `sha256` or `sha512`.
    #[arg(long = "hash-algo", value_name = "md5|sha256|sha512")]
    pub hash_algo: Option<String>,

    /// Put between the values for `--hash-columns` (default `|`, may be empty).
    #[arg(
        long = "hash-delimiter",
        value_name = "TEXT",
        allow_hyphen_values = true
    )]
    pub hash_delimiter: Option<String>,

    /// Stands in for a NULL cell in `--hash-columns` (default empty).
    #[arg(long = "hash-null", value_name = "TEXT", allow_hyphen_values = true)]
    pub hash_null: Option<String>,

    /// Strip whitespace from each value before `--hash-columns` hashes it.
    #[arg(long = "hash-trim")]
    pub hash_trim: bool,

    /// Upper-case each value before `--hash-columns` hashes it.
    #[arg(long = "hash-upper")]
    pub hash_upper: bool,

    /// Name of the column `--hash-columns` adds (default `hash_<columns>`).
    #[arg(long = "hash-name", value_name = "NAME")]
    pub hash_name: Option<String>,

    /// Add a calculated column to FILE and print the table.
    ///
    /// KIND is rank, dense_rank, row_number, running_total, percent_of_total,
    /// diff_prev, pct_change_prev, previous, next (`--calc-offset` rows away),
    /// session (visits from the timestamps in `--calc-column`, a new one after
    /// `--calc-gap` minutes) or abc (`--abc-a`, `--abc-b`). Name the value column with
    /// `--calc-column` (not for row_number), the row order with `--order-by`,
    /// columns that restart it with `--partition-by-cols`, the new column
    /// with `--calc-name`. Ranks put the largest first unless
    /// `--calc-ascending`; the others follow `--order-by` ascending unless
    /// `--calc-descending`.
    #[arg(long = "calculate", value_name = "KIND", group = "action")]
    pub calculate: Option<String>,

    /// The column `--calculate` works on.
    #[arg(long = "calc-column", value_name = "COL")]
    pub calc_column: Option<String>,

    /// `--calculate` orders largest (or latest) first.
    #[arg(long = "calc-descending", conflicts_with = "calc_ascending")]
    pub calc_descending: bool,

    /// `--calculate` orders smallest first (a rank gives the smallest 1).
    #[arg(long = "calc-ascending")]
    pub calc_ascending: bool,

    /// Name of the column `--calculate` adds (default `<column>_<kind>`).
    #[arg(long = "calc-name", value_name = "NAME")]
    pub calc_name: Option<String>,

    /// How many rows away `--calculate previous` / `next` reads (default 1).
    #[arg(long = "calc-offset", value_name = "ROWS")]
    pub calc_offset: Option<usize>,

    /// The pause in minutes after which `--calculate session` starts a new
    /// visit (default 30).
    #[arg(long = "calc-gap", value_name = "MINUTES")]
    pub calc_gap: Option<f64>,

    /// `--calculate abc`: class A ends at this running share in percent
    /// (default 80).
    #[arg(long = "abc-a", value_name = "PERCENT")]
    pub abc_a: Option<f64>,

    /// `--calculate abc`: class B ends at this running share in percent, the
    /// rest is C (default 95).
    #[arg(long = "abc-b", value_name = "PERCENT")]
    pub abc_b: Option<f64>,

    /// Ask TypeSafe AI's Jev model QUESTION about every row of FILE and print
    /// the table with the answer and its certainty as two new columns.
    ///
    /// Sends the cells of `--classify-columns` to TypeSafe AI (servers in the
    /// United States). Off until switched on in Settings > Classify with Jev, with
    /// `enabled = true` under `[jev]` in settings.toml, or OCTA_JEV_ENABLED=1;
    /// the key comes from TYPESAFE_API_KEY or Settings. With the address of
    /// your own server (Kev, Laya, Von) in Settings or OCTA_JEV_SERVER, the
    /// cells go there instead. With
    /// `--classify-category` the answer is one of the categories, with
    /// `--classify-levels` a grade on that scale, with neither yes or no.
    #[arg(long = "classify", value_name = "QUESTION", group = "action")]
    pub classify: Option<String>,

    /// Columns whose cells `--classify` sends, comma-separated.
    #[arg(long = "classify-columns", value_name = "COLS")]
    pub classify_columns: Option<String>,

    /// A category `--classify` may answer, as NAME or NAME=DESCRIPTION.
    /// Repeat it for each category (2 to 255).
    #[arg(long = "classify-category", value_name = "NAME[=DESCRIPTION]")]
    pub classify_category: Vec<String>,

    /// The scale `--classify` grades on, lowest first, comma-separated (2 to 10).
    #[arg(long = "classify-levels", value_name = "LEVELS")]
    pub classify_levels: Option<String>,

    /// Name of the answer column `--classify` adds (default category, answer
    /// or score).
    #[arg(long = "classify-name", value_name = "NAME")]
    pub classify_name: Option<String>,

    /// Count how many people get through a series of steps in FILE, in
    /// order, and where they drop out. Needs `--funnel-who`,
    /// `--funnel-event` and `--funnel-steps`.
    #[arg(long = "funnel", group = "action")]
    pub funnel: bool,

    /// The column naming a person or customer, for `--funnel`.
    #[arg(long = "funnel-who", value_name = "COL")]
    pub funnel_who: Option<String>,

    /// The column saying what happened in each row, for `--funnel`.
    #[arg(long = "funnel-event", value_name = "COL")]
    pub funnel_event: Option<String>,

    /// The date or timestamp column, for `--funnel`. Without it the rows
    /// count in file order.
    #[arg(long = "funnel-when", value_name = "COL")]
    pub funnel_when: Option<String>,

    /// The event values that make up the funnel, in order, comma-separated.
    #[arg(long = "funnel-steps", value_name = "A,B,C")]
    pub funnel_steps: Option<String>,

    /// Count a later step only within this many days of the first step.
    /// Needs `--funnel-when`.
    #[arg(long = "funnel-within-days", value_name = "DAYS")]
    pub funnel_within_days: Option<u32>,

    /// Build a cohort table from FILE: who first appeared in which period,
    /// and how many came back (or a column's sum) in each later period.
    /// Needs `--cohort-who` and `--cohort-when`.
    #[arg(long = "cohort", group = "action")]
    pub cohort: bool,

    /// The column naming a person or customer, for `--cohort`.
    #[arg(long = "cohort-who", value_name = "COL")]
    pub cohort_who: Option<String>,

    /// The date or timestamp column, for `--cohort`.
    #[arg(long = "cohort-when", value_name = "COL")]
    pub cohort_when: Option<String>,

    /// day, week, month (default), quarter or year, for `--cohort`.
    #[arg(long = "cohort-period", value_name = "PERIOD")]
    pub cohort_period: Option<String>,

    /// share (default), count or sum, for `--cohort`.
    #[arg(long = "cohort-show", value_name = "share|count|sum")]
    pub cohort_show: Option<String>,

    /// The number column `--cohort-show sum` adds up.
    #[arg(long = "cohort-sum", value_name = "COL")]
    pub cohort_sum: Option<String>,

    /// Flag numeric outlier cells in FILE per column using IQR, z-score or
    /// each value's neighbours in time.
    ///
    /// Combine with `--outlier-method`, `--outlier-cols`, and `--outlier-k`;
    /// `--outlier-method neighbours` also takes `--order-by` (required),
    /// `--outlier-window` and `--outlier-same-weekday`.
    #[arg(long, group = "action")]
    pub outliers: bool,

    /// Detection method for `--outliers`: `iqr` (default), `zscore`, or
    /// `neighbours` (each value against the values around it in the order
    /// of `--order-by`).
    #[arg(long = "outlier-method", value_name = "iqr|zscore|neighbours")]
    pub outlier_method: Option<String>,

    /// Comma-separated column names to check with `--outliers`. Defaults to
    /// all columns.
    #[arg(long = "outlier-cols", value_name = "COL[,COL,...]")]
    pub outlier_cols: Option<String>,

    /// Threshold multiplier for `--outliers`. Default 1.5 for IQR, 3.0 for
    /// z-score and neighbours.
    #[arg(long = "outlier-k", value_name = "K")]
    pub outlier_k: Option<f64>,

    /// `--outlier-method neighbours`: how many points on each side a value
    /// is compared with (default 7).
    #[arg(long = "outlier-window", value_name = "POINTS")]
    pub outlier_window: Option<usize>,

    /// `--outlier-method neighbours`: compare a value only with those on the
    /// same weekday (a Sunday with Sundays).
    #[arg(long = "outlier-same-weekday")]
    pub outlier_same_weekday: bool,

    /// Scan FILE for likely PII columns (email, phone, IBAN, credit card, SSN).
    ///
    /// Combine with `--pii-sample` to control how many rows are sampled.
    #[arg(long = "detect-pii", value_name = "FILE", group = "action")]
    pub detect_pii: Option<PathBuf>,

    /// Rows sampled per column by --detect-pii (default 500), or per table
    /// and file by --pii-map (default: the Settings row, 1,000).
    #[arg(long = "pii-sample", value_name = "N")]
    pub pii_sample: Option<usize>,

    /// Split FILE into one output file per distinct value of COL and write each group into --out-dir.
    ///
    /// Output format defaults to the source extension; override with
    /// --partition-format.
    #[arg(long = "partition-by", value_name = "COL", group = "action")]
    pub partition_by: Option<String>,

    /// Output directory for --partition-by, --split-rows and --split-size. Created if absent.
    #[arg(long = "out-dir", value_name = "DIR")]
    pub out_dir: Option<PathBuf>,

    /// Output file extension for --partition-by, --split-rows and --split-size (without the leading dot, e.g. `csv`, `parquet`).
    ///
    /// Defaults to the source file's extension.
    #[arg(long = "partition-format", value_name = "EXT")]
    pub partition_format: Option<String>,

    /// Naming for --partition-by. `flat` writes `value.ext` side by side;
    /// `folder` writes `value/part-0001.ext`; `hive` writes
    /// `col=value/data.ext`; `hive-parts` writes `col=value/part-0001.ext`.
    /// All four hold the same rows and all four reopen as one table - the
    /// choice is only about the names. Default `flat`.
    #[arg(long, value_name = "LAYOUT")]
    pub partition_layout: Option<String>,

    /// With --partition-by: write ONE Excel workbook OUT.xlsx with a sheet per
    /// value instead of a file per value. --split-rows then applies per sheet;
    /// a sheet past it, or past Excel's 1,048,575 rows, continues on
    /// "Name (2)". Takes no --out-dir.
    #[arg(long = "partition-workbook", value_name = "OUT.xlsx")]
    pub partition_workbook: Option<PathBuf>,

    /// At most N rows per output file. Works alone (splits the whole table)
    /// or with --partition-by (splits each group). Every file then gets a
    /// part number: `name_part_0001.ext`, or `part-0001.ext` inside a folder.
    #[arg(long = "split-rows", value_name = "N")]
    pub split_rows: Option<usize>,

    /// At most SIZE per output file, e.g. `25MB`, `500KB`, `1GB`
    /// (1 MB = 1,000,000 bytes; `MiB` for 1,048,576). Works alone or with
    /// --partition-by and --split-rows. Files land a little under the limit.
    #[arg(long = "split-size", value_name = "SIZE")]
    pub split_size: Option<String>,

    /// Convert every positional FILE into --out-dir as --to EXT.
    ///
    /// One failed file does not stop the run; the exit code is 1 if any failed.
    #[arg(long = "batch-convert", group = "action")]
    pub batch_convert: bool,

    /// Overwrite existing outputs in --batch-convert. Default: skip them.
    #[arg(long = "overwrite")]
    pub overwrite: bool,

    /// With --convert or --batch-convert: write each output inside a
    /// password-protected zip (AES-256), taking the passphrase from the
    /// environment variable VAR. Only a zip is written: `out.csv` becomes
    /// `out.csv.zip`. With --pseudonymize or --restore-values: the passphrase
    /// of the key file. The passphrase is never read from the command line,
    /// which would leave it in shell history and process lists.
    #[arg(long = "password-env", value_name = "VAR")]
    pub password_env: Option<String>,

    /// Group rows into time buckets: one row per --interval of COL.
    ///
    /// Needs --value-cols. Optional --agg (default sum), --group-by.
    #[arg(long = "resample", value_name = "COL", group = "action")]
    pub resample: Option<String>,

    /// Bucket size for --resample: minute|hour|day|week|month|quarter|year (default day).
    #[arg(long = "interval", value_name = "UNIT")]
    pub interval: Option<String>,

    /// Columns aggregated by --resample (comma-separated).
    #[arg(long = "value-cols", value_name = "COLS")]
    pub value_cols: Option<String>,

    /// Extra grouping columns for --resample: one series per combination.
    #[arg(long = "group-by", value_name = "COLS")]
    pub group_by: Option<String>,

    /// Add a rolling aggregate of COL over the previous --window rows.
    ///
    /// Needs --order-by and --window. Optional --agg (default mean),
    /// --partition-by-cols.
    #[arg(long = "rolling", value_name = "COL", group = "action")]
    pub rolling: Option<String>,

    /// Rows in the --rolling frame, including the current row.
    #[arg(long = "window", value_name = "N")]
    pub window: Option<usize>,

    /// Column that orders the --rolling frame. Required: a rolling aggregate
    /// over unordered rows is meaningless.
    #[arg(long = "order-by", value_name = "COL")]
    pub order_by: Option<String>,

    /// Columns that restart the --rolling frame.
    ///
    /// Spelled `--partition-by-cols` because `--partition-by` is the
    /// split-into-files action.
    #[arg(long = "partition-by-cols", value_name = "COLS")]
    pub partition_by_cols: Option<String>,

    /// Aggregate for --resample / --rolling: sum|mean|min|max|count|first|last.
    #[arg(long = "agg", value_name = "FN")]
    pub agg: Option<String>,

    /// Run SQL on a saved database connection (server-side, in the engine's native dialect).
    ///
    /// Needs --db NAME. Mutations require the connection's "Allow writes" switch.
    #[arg(long = "db-query", value_name = "SQL", group = "action")]
    pub db_query: Option<String>,
    /// Show the plan of the --sql or --db-query statement instead of running
    /// it: the steps in plain words by default, the step rows with -f json or
    /// -f csv.
    #[arg(long = "explain")]
    pub explain: bool,
    /// Print the SQL that would make a database table match FILE.
    /// Reads the table, writes nothing.
    #[arg(long, value_name = "FILE", group = "action")]
    pub sync_sql: Option<PathBuf>,
    /// Write the positional FILEs into one .xlsx, one worksheet per file.
    #[arg(long, value_name = "OUT.xlsx", group = "action")]
    pub to_workbook: Option<PathBuf>,
    /// With --to-workbook: add a native Excel pivot table over the first
    /// file's sheet, whose columns are this column's values.
    #[arg(long, value_name = "COL")]
    pub pivot_on: Option<String>,
    /// The column the --to-workbook pivot sums (or counts, averages...).
    #[arg(long, value_name = "COL")]
    pub pivot_value: Option<String>,
    /// How the pivot aggregates --pivot-value: sum (default), count, avg,
    /// min or max.
    #[arg(long, value_name = "AGG")]
    pub pivot_agg: Option<String>,
    /// The pivot's row fields (comma separated). Default: every column but
    /// --pivot-on and --pivot-value.
    #[arg(long, value_name = "COLS")]
    pub pivot_group: Option<String>,
    /// Target table for --sync-sql, as SCHEMA.TABLE.
    #[arg(long, value_name = "SCHEMA.TABLE")]
    pub sync_table: Option<String>,
    /// Key columns matching file rows to table rows (comma separated).
    #[arg(long, value_name = "COLS")]
    pub sync_on: Option<String>,

    /// List schemas and tables of a saved database connection. Needs --db.
    #[arg(long = "db-tables", group = "action")]
    pub db_tables: bool,

    /// List every table of the places named with --in-db, read from the
    /// database's catalogue only: kind, rows, size, column count and last
    /// change where the database keeps them.
    ///
    /// Prints what it will touch and asks before starting; --yes answers for
    /// you. --overview-columns prints every column instead.
    #[arg(long = "db-overview", group = "action")]
    pub db_overview: bool,

    /// A database place --db-overview, --search and --pii-map read:
    /// CONNECTION, CONNECTION/SCHEMA, or on an engine with catalogs
    /// CONNECTION/CATALOG or CONNECTION/CATALOG/SCHEMA. Repeat for more.
    #[arg(long = "in-db", value_name = "CONNECTION[/SCHEMA]")]
    pub in_db: Vec<String>,

    /// Start --db-overview, --search or --pii-map without asking. Without it,
    /// they ask Start? [y/N] on a terminal, and run nothing when there is none.
    #[arg(long)]
    pub yes: bool,

    /// --db-overview prints every column (type, nullable) instead of every
    /// table.
    #[arg(long = "overview-columns")]
    pub overview_columns: bool,

    /// Search the places named with --in-db, --in-cloud and --in-folder for
    /// TEXT in every column of every table and file.
    ///
    /// Databases that can search on their server do so; the others, and
    /// files, are read up to the initial-load row cap (--rows) and searched
    /// here. Prints what it will touch and asks before starting; --yes
    /// answers for you. Hits go to stdout as source, row, column and value.
    #[arg(long = "search", value_name = "TEXT", group = "action")]
    pub search: Option<String>,

    /// How --search matches: plain (the default, ignores case), wildcard
    /// (* and ?) or regex. A regular expression cannot search a database.
    #[arg(long = "search-mode", value_enum, value_name = "MODE")]
    pub search_mode: Option<SearchModeArg>,

    /// List the columns that look like personal data in the places named
    /// with --in-db, --in-cloud and --in-folder, from the first rows of
    /// every table and file (--pii-sample, else the Settings row, 1,000 by
    /// default). Prints what it will touch and asks before starting.
    #[arg(long = "pii-map", group = "action")]
    pub pii_map: bool,

    /// A cloud folder --search and --pii-map read (s3://, az://, gs://).
    /// Repeat for more.
    #[arg(long = "in-cloud", value_name = "URL")]
    pub in_cloud: Vec<String>,

    /// A folder on this computer --search and --pii-map read. Repeat for more.
    #[arg(long = "in-folder", value_name = "PATH")]
    pub in_folder: Vec<PathBuf>,

    /// Write the positional FILE into a database table (SCHEMA.TABLE).
    ///
    /// Needs --db; refused unless the connection allows writes.
    #[arg(long = "db-write-table", value_name = "SCHEMA.TABLE", group = "action")]
    pub db_write_table: Option<String>,

    /// Saved connection name or id (Settings -> Databases) for the --db-*
    /// actions.
    #[arg(long = "db", value_name = "CONNECTION")]
    pub db: Option<String>,

    /// Read a saved REST/JSON API endpoint (Settings -> API endpoints) as a table.
    ///
    /// Takes the connection's name, never a URL: the host and its credential
    /// were chosen when the connection was saved.
    #[arg(long = "api", value_name = "CONNECTION", group = "action")]
    pub api: Option<String>,

    /// Path under the endpoint's base URL, overriding the connection's own.
    #[arg(long = "api-path", value_name = "PATH")]
    pub api_path: Option<String>,

    /// Write mode for --db-write-table and --db-copy.
    #[arg(long = "db-write-mode", value_enum, default_value_t = DbWriteModeArg::Create)]
    pub db_write_mode: DbWriteModeArg,

    /// Columns --db-write-mode update matches rows on. Default: the table's primary key.
    #[arg(long = "db-key", value_name = "COL[,COL...]", value_delimiter = ',')]
    pub db_key: Vec<String>,

    /// Catalog (top namespace level) for a three-level engine.
    ///
    /// Only Trino, Snowflake, Databricks and BigQuery have one; passing it to any other
    /// engine is an error. With --db-tables and no catalog, the catalogs
    /// themselves are listed.
    #[arg(long = "db-catalog", value_name = "NAME", requires = "db")]
    pub db_catalog: Option<String>,

    /// Copy SCHEMA.TABLE from --db to another saved connection, server to server.
    ///
    /// Requires --db-copy-to.
    #[arg(
        long = "db-copy",
        value_name = "SCHEMA.TABLE",
        group = "action",
        requires = "db"
    )]
    pub db_copy: Option<String>,

    /// Target connection for --db-copy (a saved connection name or id).
    #[arg(long = "db-copy-to", value_name = "CONNECTION")]
    pub db_copy_to: Option<String>,

    /// Target SCHEMA.TABLE for --db-copy. Default: the source's.
    #[arg(long = "db-copy-target", value_name = "SCHEMA.TABLE")]
    pub db_copy_target: Option<String>,

    /// Target catalog for --db-copy on a three-level engine.
    #[arg(long = "db-copy-target-catalog", value_name = "NAME")]
    pub db_copy_target_catalog: Option<String>,

    /// Export the tables of SCHEMA in --db to files in --out-dir, one file per table.
    ///
    /// --to picks the format: parquet (default), csv, tsv or jsonl. Each
    /// table is read page by page, so its size does not matter. A file that
    /// is already there is skipped unless --overwrite; one failed table does
    /// not stop the rest, but makes the exit code 1.
    #[arg(
        long = "db-export",
        value_name = "SCHEMA",
        group = "action",
        requires = "db"
    )]
    pub db_export: Option<String>,

    /// Tables for --db-export, comma separated. Default: every table of the schema.
    #[arg(long = "db-export-tables", value_name = "T1,T2", value_delimiter = ',')]
    pub db_export_tables: Vec<String>,

    /// Start the MCP (Model Context Protocol) server on stdin/stdout.
    ///
    /// Mutually exclusive with the other action flags. Tools mirror the CLI
    /// surface: read_table, schema, list_tables, count_rows, run_sql, convert.
    /// Defaults (row + cell caps) come from Settings -> MCP.
    #[arg(long, group = "action")]
    pub mcp: bool,

    /// Print a shell completion script for SHELL to stdout.
    ///
    /// `eval "$(octa --completions zsh)"` wires completions up for the current
    /// shell; `install.sh` writes the files for every shell it can find.
    /// Generated from this very argument list, so a new flag is completed the
    /// moment it exists.
    #[arg(long, value_name = "SHELL", group = "action")]
    pub completions: Option<clap_complete::Shell>,

    /// With `--mcp`, omit the file-writing tools (`write_table`, `edit_table`,
    /// `convert`) so the server exposes a read-only surface.
    #[arg(long)]
    pub mcp_read_only: bool,

    /// With `--mcp`, advertise ONLY these tools. Takes group names
    /// (core, quality, compare, combine, reshape, databases, cloud, write) and
    /// individual tool names, comma-separated: `--mcp-tools core,databases` or
    /// `--mcp-tools read_table,run_sql`. Without it every tool is advertised.
    ///
    /// This is how you keep an agent's context small: the client reads the
    /// whole tool list once and carries it in every request to its model.
    #[arg(long, value_name = "LIST", value_delimiter = ',')]
    pub mcp_tools: Vec<String>,

    /// With `--mcp`, advertise everything EXCEPT these, in the same spelling as
    /// `--mcp-tools`. Applied after it, so the two combine:
    /// `--mcp-tools core,write --mcp-without convert`.
    #[arg(long, value_name = "LIST", value_delimiter = ',')]
    pub mcp_without: Vec<String>,

    /// Number of rows for --head / --tail / --sample.
    #[arg(short = 'n', long = "lines", default_value_t = 20, value_name = "N")]
    pub lines: usize,

    /// Seed for --sample and --test-data, for reproducible output. Default 0.
    #[arg(long = "seed", default_value_t = 0, value_name = "N")]
    pub seed: u64,

    /// SQL query string for --sql.
    #[arg(short = 'q', long = "query", value_name = "QUERY")]
    pub query: Option<String>,

    /// Target dialect / language for --export-schema.
    #[arg(
        short = 't',
        long = "target",
        value_enum,
        default_value_t = SchemaTargetArg::Postgres,
        value_name = "TARGET"
    )]
    pub target: SchemaTargetArg,

    /// For --compare-schemas only: the table name to read from FILE_A
    /// when the source is multi-table (SQLite, DuckDB, GeoPackage).
    #[arg(long = "table-a", value_name = "NAME")]
    pub table_a: Option<String>,

    /// For --compare-schemas only: the table name to read from FILE_B
    /// when the source is multi-table.
    #[arg(long = "table-b", value_name = "NAME")]
    pub table_b: Option<String>,

    /// For --validate-schema only: path to the expected JSON Schema
    /// file (typically one produced by --export-schema -t json-schema).
    #[arg(long = "expect-schema", value_name = "SCHEMA_FILE")]
    pub expect_schema: Option<PathBuf>,

    /// For --schema, --head, --tail, --sample, --describe,
    /// --validate-schema, --unique-columns, --report, --check-references
    /// and --compare-distributions: the table to read from FILE when it
    /// holds several. Without it the first table is read.
    #[arg(long = "table", value_name = "NAME")]
    pub table: Option<String>,

    /// For --describe only: number of sample rows to preview
    /// (default 5, max 100).
    #[arg(long = "sample-rows", value_name = "N")]
    pub sample_rows: Option<usize>,

    /// For --describe only: also report the file's physical layout - row
    /// groups, compression, encodings and column statistics. Parquet only
    /// for now; other formats report their size and nothing more.
    #[arg(long = "deep")]
    pub deep: bool,

    /// Compare against a live database table instead of a second file.
    /// Names a saved connection (see --db-tables); pair with
    /// --diff-db-table. With this set, --diff takes a single file.
    #[arg(long = "diff-db", value_name = "CONN")]
    pub diff_db: Option<String>,

    /// Table on the --diff-db connection, as SCHEMA.TABLE or
    /// CATALOG.SCHEMA.TABLE. An unqualified name uses the connection's
    /// own database.
    #[arg(long = "diff-db-table", value_name = "TABLE", requires = "diff_db")]
    pub diff_db_table: Option<String>,

    /// Compression codec for the written file. Parquet targets only;
    /// ignored by other formats. One of: uncompressed, snappy, zstd,
    /// gzip, lz4. Applies to --convert and --batch-convert.
    #[arg(long = "compression", value_name = "CODEC", value_parser = parse_codec)]
    pub compression: Option<String>,

    /// Rows per Parquet row group. Larger groups scan faster, smaller
    /// groups let readers skip more precisely. Applies to --convert and
    /// --batch-convert.
    #[arg(long = "row-group-size", value_name = "N")]
    pub row_group_size: Option<usize>,

    /// What becomes of a time zone the written format cannot hold (Excel,
    /// CSV, JSON, ...): lose writes the clock alone, text writes the date and
    /// time as text with its zone, column adds a text column with the zone.
    /// Without it the answer in Settings counts, and while that is to ask,
    /// the clock is written alone with a note. Applies to --convert and
    /// --batch-convert.
    #[arg(long = "time-zones", value_name = "WAY", value_parser = parse_time_zones)]
    pub time_zones: Option<octa::data::zone_save::ZoneSave>,

    /// Character set for every CSV, TSV, text or fixed-width file written:
    /// utf-8 (default), utf-8-bom, utf-16le, utf-16be, windows-1252,
    /// iso-8859-15, windows-1250, windows-1251, windows-1253, windows-1254,
    /// windows-1257, shift_jis, gb18030, big5, euc-kr, or any WHATWG label. Applies to
    /// --convert, --batch-convert, --harmonise-schema and --db-export, and is
    /// refused for a target that is not CSV, TSV, text or fixed width.
    #[arg(long = "encoding", value_name = "NAME")]
    pub encoding: Option<String>,

    /// Write the closest plain letter for characters --encoding cannot store
    /// (o for ő, a straight quote for a curly one, ? for the rest). Without
    /// it such a write stops, lists them and writes nothing.
    #[arg(long = "replace-unstorable")]
    pub replace_unstorable: bool,

    /// Column widths for a fixed-width output (.fwf, .prn), one per column,
    /// comma separated (30,12,8). Without it every column is as wide as its
    /// longest value.
    #[arg(long = "fwf-widths", value_name = "LIST", value_delimiter = ',')]
    pub fwf_widths: Option<Vec<usize>>,

    /// Leave the column names out of a fixed-width output.
    #[arg(long = "fwf-no-header")]
    pub fwf_no_header: bool,

    /// No space between the columns of a fixed-width output (an exact
    /// layout; Octa then cannot find the columns when it reads the file).
    #[arg(long = "fwf-no-gap")]
    pub fwf_no_gap: bool,

    /// Cut fixed-width values longer than their column instead of stopping.
    #[arg(long = "fwf-cut")]
    pub fwf_cut: bool,

    /// For --unique-columns only: maximum combo size to test (1 = single columns, 2 = + pairs, 3 = + triples).
    ///
    /// Clamped to [1, 3]. Default 1.
    #[arg(long = "max-combo", value_name = "N", default_value_t = 1)]
    pub max_combo: usize,

    /// Output format used by every action that prints a table.
    #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Tsv)]
    pub format: OutputFormat,

    /// Override the initial-load row cap for streaming formats (Parquet, CSV, TSV) for this single invocation.
    ///
    /// Accepts a number (commas allowed, e.g. `5,000,000`) or `all` to load every
    /// row. Defaults to the compiled-in cap (2 million rows).
    #[arg(long, value_name = "N|all")]
    pub rows: Option<String>,

    /// How large a `.gz` / `.zst` input may grow when unpacked, for this invocation or MCP server.
    ///
    /// Accepts megabytes (commas allowed, 1 MB = 1,000,000 bytes, as in Settings) or
    /// `unlimited`. Without it, the Settings value in settings.toml applies, else 4 GB.
    #[arg(long, value_name = "MB|unlimited")]
    pub max_decompressed: Option<String>,

    /// Files to open in the GUI when no action flag is given.
    ///
    /// Ignored (with a warning) when an action flag is set.
    #[arg(value_name = "FILE")]
    pub files: Vec<PathBuf>,

    /// List a cloud bucket or prefix: `s3://bucket/prefix/`, `az://...`, `gs://...`.
    ///
    /// One folder level by default; add --recursive to flatten everything
    /// under the prefix. Credentials come from a saved connection covering the
    /// URL, else the ambient chain (AWS_* env, cached SSO, az login, gcloud
    /// ADC).
    #[arg(long = "cloud-ls", value_name = "URL", group = "action")]
    pub cloud_ls: Option<String>,

    /// Download one cloud object to a local file. Needs --out.
    #[arg(long = "cloud-get", value_name = "URL", group = "action")]
    pub cloud_get: Option<String>,

    /// Upload a local file to a cloud object. Needs --to.
    #[arg(long = "cloud-put", value_name = "FILE", group = "action")]
    pub cloud_put: Option<PathBuf>,

    /// Copy a cloud object, or a whole prefix, to --to.
    ///
    /// A source ending in `/` copies the folder recursively. Within one bucket
    /// the backend copies server-side; across buckets, accounts or providers
    /// the object is streamed in blocks, so size does not drive memory.
    #[arg(long = "cloud-copy", value_name = "URL", group = "action")]
    pub cloud_copy: Option<String>,

    /// Move a cloud object, or a whole prefix, to --to (copy, then delete).
    ///
    /// Object stores have no rename. The delete only runs once every copy has
    /// succeeded, so an interrupted move leaves the source intact.
    #[arg(long = "cloud-move", value_name = "URL", group = "action")]
    pub cloud_move: Option<String>,

    /// Delete a cloud object, or a whole prefix with --recursive.
    ///
    /// Cannot be undone unless the bucket has versioning enabled.
    #[arg(long = "cloud-delete", value_name = "URL", group = "action")]
    pub cloud_delete: Option<String>,

    /// Destination: a cloud URL for --cloud-put / --cloud-copy / --cloud-move,
    /// or the target extension for --batch-convert (no leading dot, e.g.
    /// `csv`, `parquet`, `json`).
    ///
    /// One flag for both because the actions are mutually exclusive, the same
    /// way --out-dir is shared with --partition-by.
    #[arg(long = "to", value_name = "URL|EXT")]
    pub to: Option<String>,

    /// Output file for --cloud-get and for --harmonise-schema --combine.
    #[arg(long = "out", value_name = "FILE")]
    pub out: Option<PathBuf>,

    /// Recurse into every object under the prefix.
    ///
    /// For --cloud-ls this flattens the listing; for --cloud-delete it is the
    /// required confirmation that a folder delete is meant; for
    /// --schema-drift it walks subdirectories; with --search and --pii-map
    /// it reads the subfolders of every --in-cloud and --in-folder too.
    #[arg(long = "recursive")]
    pub recursive: bool,

    /// With --cloud-ls on a file: list the versions its bucket keeps of it,
    /// newest first (S3, Azure and Google Cloud with versioning on).
    #[arg(long = "versions")]
    pub versions: bool,

    /// With --cloud-get or --cloud-copy: read this stored version of the
    /// source (an id from --cloud-ls --versions) instead of the current one.
    /// --cloud-copy onto the source's own address restores that version.
    #[arg(long = "version-id", value_name = "ID")]
    pub version_id: Option<String>,

    /// Scan a folder and report which files disagree about their columns.
    /// Exits 1 when they do, so a CI step can gate on it.
    #[arg(long = "schema-drift", value_name = "DIR", group = "action")]
    pub schema_drift: Option<PathBuf>,

    /// Let DuckDB scan the file in place instead of loading it into memory.
    /// Applies to --sql over a Parquet, CSV or JSON file; every other action
    /// needs the rows themselves and says so rather than ignoring the flag.
    #[arg(long = "stream")]
    pub stream: bool,

    /// Rank likely relationships between the tables in DIR.
    #[arg(long = "relationships", value_name = "DIR", group = "action")]
    pub relationships: Option<PathBuf>,

    /// Compare two or more folders file by file. FOLDER arguments are local
    /// paths or cloud URLs (s3://, az://, gs://, sftp://, davs://, hf://datasets/). Files are
    /// matched by their path inside each folder; copies of equal size are
    /// compared by a BLAKE3 hash of their contents. Prints one row per file
    /// (status same / different / missing) and exits 1 when anything differs
    /// or is missing, 0 when every file is the same everywhere.
    #[arg(long = "compare-folders", group = "action")]
    pub compare_folders: bool,

    /// With --compare-folders: compare only the top level of each folder.
    // Which action a flag like this belongs to is checked in
    // `detect_action` (`stray_modifier`), never with clap's `requires`.
    #[arg(long = "no-recursive")]
    pub no_recursive: bool,

    /// Check FILE's values against a rules file. Exits 1 on any violation.
    #[arg(long = "check", value_name = "FILE", group = "action")]
    pub check: Option<PathBuf>,

    /// Rules file (TOML) listing the checks to run (--check).
    #[arg(long = "rules", value_name = "FILE")]
    pub rules: Option<PathBuf>,

    /// Compare two versions of the same dataset (values, not just columns).
    #[arg(
        long = "drift-report",
        value_name = "FILE",
        num_args = 2,
        group = "action"
    )]
    pub drift_report: Option<Vec<PathBuf>>,

    /// Fail (exit 1) when a metric changed more than the given fraction,
    /// e.g. --fail-on null_rate:0.05,rows:0.1 (--drift-report).
    #[arg(long = "fail-on", value_name = "SPEC")]
    pub fail_on: Option<String>,

    /// Rewrite every file in a folder to one common schema, writing copies
    /// into --out-dir. The originals are never modified. Exits 1 if any file
    /// was refused.
    #[arg(long = "harmonise-schema", value_name = "DIR", group = "action")]
    pub harmonise_schema: Option<PathBuf>,

    /// Fold the folder into ONE file instead of writing a harmonised copy of
    /// each, adding a `source_file` column saying where every row came from.
    /// Requires --out FILE rather than --out-dir DIR (--harmonise-schema).
    #[arg(long = "combine")]
    pub combine: bool,

    /// Take the target schema from this file instead of the shape most files
    /// in the folder already have (--harmonise-schema).
    #[arg(long = "target-file", value_name = "FILE")]
    pub target_file: Option<PathBuf>,

    /// Treat column names differing only in case as the same column
    /// (--schema-drift, --harmonise-schema).
    #[arg(long = "ignore-case")]
    pub ignore_case: bool,

    /// List the saved cloud and database connections (names and targets only,
    /// never secrets).
    #[arg(long = "list-connections", group = "action")]
    pub list_connections: bool,

    /// Add or update a saved connection from a `key=value,key=value` spec.
    ///
    /// `kind=` and `name=` are always required. A connection with the same
    /// name is replaced wholesale, keeping its id and therefore its stored
    /// secret, so re-running a provisioning script is idempotent; keys you
    /// leave out go back to their defaults. Unknown keys are an error rather
    /// than ignored, so a typo cannot produce a connection pointing nowhere.
    ///
    /// Cloud (kind=s3|azure|gcs): bucket, region, endpoint, prefix, account,
    /// profile, account_level, anonymous, allow_writes, force_path_style,
    /// allow_http.
    /// Database (kind=postgres|mysql|mssql|oracle|redshift|cockroachdb|
    /// yugabytedb|hana|mongodb|cassandra|elasticsearch|opensearch|dynamodb|
    /// cosmosdb|firestore|clickhouse|exasol|trino|athena|snowflake|
    /// databricks|bigquery): host, port, database, user,
    /// allow_writes, query_timeout; postgres, redshift, cockroachdb,
    /// yugabytedb, mysql, hana, mongodb and cassandra also sslmode
    /// (disable|prefer|require|verify-ca|verify-full, or MySQL's
    /// disabled|preferred|required|verify_identity), sslrootcert (CA file)
    /// and hostaddr (IP address to dial instead of host); mongodb also srv
    /// (true for a mongodb+srv address) and authsource (auth database,
    /// default admin); elasticsearch, opensearch and clickhouse also
    /// password_over_http
    /// (true to send the password or API key over plain http:// to another
    /// computer, on a network you trust).
    ///
    /// Pass the password / access key via --secret-env, never in the spec.
    #[arg(long = "add-connection", value_name = "SPEC", group = "action")]
    pub add_connection: Option<String>,

    /// List the saved libraries: name, kind, what each maps and how a query
    /// writes its tables. Connects to nothing.
    #[arg(long = "list-libraries", group = "action")]
    pub list_libraries: bool,

    /// Download the text recognition models (about 12 MB) that read scanned
    /// PDF pages and pictures, into the settings folder (OCTA_CONFIG_DIR
    /// moves it). Needs no file.
    #[arg(long = "download-ocr-models", group = "action")]
    pub download_ocr_models: bool,

    /// Add or update a saved library from a `key=value,key=value` spec.
    ///
    /// `name=` is required, then `connection=` (a saved database or cloud
    /// connection, by name or id) or `path=` (a local folder or file).
    /// Narrow a database with `catalog=`, `schema=` and `table=`; pick a
    /// cloud object or folder with `key=` (a folder ends in `/`); pick one
    /// table of a file with `table=`. `fetch_all=true` lifts the row cap for
    /// tables the library has to fetch. `subfolders=` says how a folder's
    /// subfolders become tables: `off` (the default, only its own files),
    /// `files` (every file, its folder the schema), `folders` (each folder
    /// one table), `names` (files of one name one table) or `one_table`
    /// (the whole folder, also a Delta, Iceberg or Lance table). A library with the same name is
    /// replaced, keeping its id. Only the name is checked; nothing connects.
    #[arg(long = "add-library", value_name = "SPEC", group = "action")]
    pub add_library: Option<String>,

    /// Remove a saved library by name or id.
    #[arg(long = "remove-library", value_name = "NAME", group = "action")]
    pub remove_library: Option<String>,

    /// Reach a saved library's source: log in to a database, or say how
    /// many tables a file, folder or cloud folder maps.
    /// Exits 1 when it cannot be reached. Fetches no rows.
    #[arg(long = "test-library", value_name = "NAME", group = "action")]
    pub test_library: Option<String>,

    /// Remove a saved connection by name or id, and drop its stored secret.
    #[arg(long = "remove-connection", value_name = "NAME", group = "action")]
    pub remove_connection: Option<String>,

    /// Name of an environment variable holding the secret for
    /// --add-connection.
    ///
    /// Read from the environment rather than the command line so it stays out
    /// of `ps` output and shell history. Database: the password. S3:
    /// `ACCESS_KEY_ID:SECRET_ACCESS_KEY[:TOKEN]`. Azure: the account key, or a
    /// SAS token. GCS uses application-default credentials and takes none.
    #[arg(long = "secret-env", value_name = "VAR")]
    pub secret_env: Option<String>,

    /// Name of an environment variable holding a GCS connection's HMAC key
    /// pair for --add-connection, as `ACCESS_ID:SECRET`.
    ///
    /// Only Delta and Iceberg tables in a library read with it (DuckDB
    /// reaches Google Cloud Storage with HMAC keys alone). Read from the
    /// environment, like --secret-env.
    #[arg(long = "hmac-env", value_name = "VAR")]
    pub hmac_env: Option<String>,

    /// Print the flag list (same text for -h and --help).
    #[arg(short = 'h', long = "help", action = clap::ArgAction::HelpShort, value_parser = clap::value_parser!(bool))]
    pub help: Option<bool>,

    /// Print the flag list plus worked examples for every action.
    #[arg(long = "help-all", action = clap::ArgAction::HelpLong, value_parser = clap::value_parser!(bool))]
    pub help_all: Option<bool>,
}

/// Output format flag shared across actions.
#[derive(ValueEnum, Clone, Copy, Debug, Default)]
pub enum OutputFormat {
    /// Tab-separated values (default). One row per line, TAB between fields,
    /// header row first.
    #[default]
    Tsv,
    /// JSON array of row objects, keyed by column name. Two-space indented.
    Json,
    /// CSV per RFC 4180. Fields containing comma/quote/newline are quoted.
    Csv,
}

/// `--target` selector for `--export-schema`. Mirrors the library's
/// [`SchemaTarget`]; kept as a separate clap `ValueEnum` so the library
/// type stays free of a `clap` dependency. Clap derives kebab-case value
/// names (`json-schema`, ...) from the variant identifiers.
#[derive(ValueEnum, Clone, Copy, Debug, Default)]
pub enum SchemaTargetArg {
    /// SQL DDL - Postgres dialect.
    #[default]
    Postgres,
    /// SQL DDL - MySQL dialect.
    Mysql,
    /// SQL DDL - SQLite dialect.
    Sqlite,
    /// SQL DDL - Databricks (Spark SQL / Delta) dialect.
    Databricks,
    /// SQL DDL - Snowflake dialect.
    Snowflake,
    /// SQL DDL - Microsoft SQL Server (T-SQL) dialect.
    Mssql,
    /// Pydantic v2 `BaseModel`.
    Pydantic,
    /// TypeScript `interface`.
    Typescript,
    /// JSON Schema (draft 2020-12).
    JsonSchema,
    /// Rust `struct` with serde derives.
    Rust,
}

impl SchemaTargetArg {
    /// Map the CLI flag value onto the library's [`SchemaTarget`].
    pub(super) fn to_schema_target(self) -> SchemaTarget {
        match self {
            Self::Postgres => SchemaTarget::PostgresSqlDdl,
            Self::Mysql => SchemaTarget::MysqlSqlDdl,
            Self::Sqlite => SchemaTarget::SqliteSqlDdl,
            Self::Databricks => SchemaTarget::DatabricksSqlDdl,
            Self::Snowflake => SchemaTarget::SnowflakeSqlDdl,
            Self::Mssql => SchemaTarget::MssqlSqlDdl,
            Self::Pydantic => SchemaTarget::PydanticV2,
            Self::Typescript => SchemaTarget::TypeScript,
            Self::JsonSchema => SchemaTarget::JsonSchema,
            Self::Rust => SchemaTarget::RustStruct,
        }
    }
}

/// Write-mode enum mirrored from [`octa::sql::WriteMode`] so the CLI keeps
/// the library type free of a `clap` dependency.
#[derive(ValueEnum, Clone, Copy, Debug, Default)]
pub enum SqlWriteModeArg {
    /// Error if the target table already exists.
    #[default]
    Create,
    /// Drop the target table (if any) and recreate it.
    Replace,
    /// Insert into an existing target table.
    Append,
}

impl SqlWriteModeArg {
    pub(super) fn to_write_mode(self) -> octa::sql::WriteMode {
        match self {
            Self::Create => octa::sql::WriteMode::Create,
            Self::Replace => octa::sql::WriteMode::Replace,
            Self::Append => octa::sql::WriteMode::Append,
        }
    }
}

/// Write mode of the --db-* actions, mirrored from
/// [`octa::db::DbWriteMode`].
#[derive(ValueEnum, Clone, Copy, Debug, Default, PartialEq)]
pub enum DbWriteModeArg {
    /// Error if the target table already exists.
    #[default]
    Create,
    /// Drop the target table (if any) and recreate it.
    Replace,
    /// Insert into an existing target table.
    Append,
    /// Change the rows whose key is in the table, add the others.
    Update,
}

impl DbWriteModeArg {
    pub(super) fn to_db_write_mode(self, key: &[String]) -> octa::db::DbWriteMode {
        match self {
            Self::Create => octa::db::DbWriteMode::Create,
            Self::Replace => octa::db::DbWriteMode::Replace,
            Self::Append => octa::db::DbWriteMode::Append,
            Self::Update => octa::db::DbWriteMode::Update(key.to_vec()),
        }
    }
}

/// --search-mode, mirrored from [`octa::data::SearchMode`] so the library
/// needs no clap.
#[derive(ValueEnum, Clone, Copy, Debug)]
pub enum SearchModeArg {
    Plain,
    Wildcard,
    Regex,
}

impl SearchModeArg {
    pub(super) fn to_search_mode(self) -> octa::data::SearchMode {
        match self {
            Self::Plain => octa::data::SearchMode::Plain,
            Self::Wildcard => octa::data::SearchMode::Wildcard,
            Self::Regex => octa::data::SearchMode::Regex,
        }
    }
}

/// `NAME=PATH` pair parsed from a repeatable CLI flag. Used by `--sql-table`
/// and `--sql-attach`.
#[derive(Debug, Clone)]
pub struct NamedPath {
    pub name: String,
    pub path: PathBuf,
}

/// Parse a list of `NAME=PATH` strings into a list of [`NamedPath`]s.
/// `flag` is used for the error message so the user knows which flag was
/// malformed.
pub fn parse_named_paths(
    raw: &[String],
    flag: &'static str,
) -> Result<Vec<NamedPath>, &'static str> {
    let mut out = Vec::with_capacity(raw.len());
    for entry in raw {
        let (name, path) = entry.split_once('=').ok_or(missing_eq_message(flag))?;
        if name.trim().is_empty() {
            return Err(missing_name_message(flag));
        }
        if path.trim().is_empty() {
            return Err(missing_path_message(flag));
        }
        out.push(NamedPath {
            name: name.trim().to_string(),
            path: PathBuf::from(path.trim()),
        });
    }
    Ok(out)
}

fn missing_eq_message(flag: &'static str) -> &'static str {
    match flag {
        "--sql-table" => "--sql-table expects NAME=PATH",
        "--sql-attach" => "--sql-attach expects ALIAS=PATH",
        _ => "expected NAME=PATH",
    }
}
fn missing_name_message(flag: &'static str) -> &'static str {
    match flag {
        "--sql-table" => "--sql-table NAME is empty",
        "--sql-attach" => "--sql-attach ALIAS is empty",
        _ => "name half of NAME=PATH is empty",
    }
}
fn missing_path_message(flag: &'static str) -> &'static str {
    match flag {
        "--sql-table" => "--sql-table PATH is empty",
        "--sql-attach" => "--sql-attach PATH is empty",
        _ => "path half of NAME=PATH is empty",
    }
}

/// Parse the `--rows` flag value. Accepts `all` (case-insensitive) or an
/// integer with optional comma thousand separators. Returns `usize::MAX`
/// for `all`. The returned value is meant to be fed into
/// [`octa::formats::InitialLoadRowsGuard::new`].
pub fn parse_rows_flag(s: &str) -> Result<usize, String> {
    let trimmed = s.trim();
    if trimmed.eq_ignore_ascii_case("all") {
        return Ok(usize::MAX);
    }
    let stripped: String = trimmed.chars().filter(|c| *c != ',' && *c != '_').collect();
    stripped
        .parse::<usize>()
        .map_err(|e| format!("invalid --rows value `{s}`: {e} (expected a number or `all`)"))
}

/// Parse `--max-decompressed MB|unlimited` into bytes (`u64::MAX` = unlimited).
pub fn parse_max_decompressed_flag(s: &str) -> Result<u64, String> {
    let trimmed = s.trim();
    if trimmed.eq_ignore_ascii_case("unlimited") {
        return Ok(u64::MAX);
    }
    let stripped: String = trimmed.chars().filter(|c| *c != ',' && *c != '_').collect();
    stripped
        .parse::<u64>()
        .map(|mb| mb.saturating_mul(1_000_000))
        .map_err(|e| {
            format!(
                "invalid --max-decompressed value `{s}`: {e} (expected megabytes or `unlimited`)"
            )
        })
}

#[cfg(test)]
#[path = "args_tests.rs"]
mod tests;
