# Tools Reference

The MCP server exposes the tools below. Most are **read-only** against a
file argument. The file-writing exceptions are `convert` (writes a new
output file), `write_table` (writes model-supplied rows to a new file),
`edit_table` (edits an existing file in place), `transform_columns`
(rename / cast / drop columns, writes back), `anonymize` (mask /
scramble columns, writes the result), `pseudonymize` (values into codes,
writes the result and a key file), `restore_values` (those codes back into
values, writes the result), `hash_columns` (adds a hash
column, writes the result), `calculate_column` (adds a rank, running
total or change column, writes the result), `classify_rows` (labels rows
through TypeSafe AI, writes the result), `partition_table` (writes one
file per group), `write_workbook` (writes one `.xlsx` holding several
tables) and `sepa_transfer` (writes a SEPA transfer file). The live-database write tools (`write_db_table`,
`copy_db_table`) and `run_sql`'s `write_to` are gated the same way. All
of these are dropped when the server is started with `--mcp-read-only`.

## Which tools reach the model, and when

All of the tools below exist in every build. What differs is how many of them
are described to a model at any one time, because those descriptions are not
free: together they are about **56,000 tokens** of text and JSON schema, and a
model has to be told about a tool before it can call one.

There are three separate switches, for three different jobs:

| Switch                                                                                       | Where              | What it is for                                                                                                                    |
|----------------------------------------------------------------------------------------------|--------------------|-----------------------------------------------------------------------------------------------------------------------------------|
| [`--mcp-read-only`](../setup.md#read-only-mode)                                              | MCP flag           | **Safety.** Nothing can change a file, a tab or a database. Wins over everything else.                                            |
| [`--mcp-tools` / `--mcp-without`](../setup.md#advertising-fewer-tools)                       | MCP flag           | **Context size.** The client reads the tool list once and carries it in every request to its model, so a smaller list is cheaper. |
| [Assistant tools](../../usage/assistant-setup.md#choosing-which-tools-the-assistant-may-use) | Settings, GUI only | **Preference.** Which tools Octa's own assistant may use at all, on this machine.                                                 |

Why an MCP flag rather than a setting: an MCP server is launched by its client,
from that client's own config file, and different clients want different
surfaces from the same Octa install. A flag lives in exactly that config; a
global setting would apply to all of them at once.

Why the assistant gets an extra trick: Octa builds the assistant's requests
itself, so it can send the `core` group up front and **load a group during the
conversation** when a job needs it. Over MCP the client owns the tool list and
decides what reaches its model, so a static filter is the only lever that
works. See
[Token count](../../usage/assistant-setup.md#token-count) for how the assistant side
behaves.

The groups, with roughly what each costs a request:

| Group       | Tools | Approx. tokens | For                                                                                                                             |
|-------------|-------|----------------|---------------------------------------------------------------------------------------------------------------------------------|
| `core`      | 12    | ~7,600         | reading, schemas, counting, search, profiling, SQL                                                                              |
| `quality`   | 15    | ~8,200         | duplicates, outliers, PII, rules, correlations, the report                                                                      |
| `compare`   | 8     | ~4,900         | schema and row differences, drift, merging versions                                                                             |
| `combine`   | 7     | ~5,000         | unions, joins, join keys, reconciling column names                                                                              |
| `reshape`   | 23    | ~16,800        | pivot, resample, dedupe, impute, mask, pseudonymise, forecast, seasonality, cohorts, funnels, RFM, bands, units, reference data |
| `databases` | 13    | ~6,000         | live database connections, APIs, their tables and queries                                                                       |
| `cloud`     | 4     | ~1,300         | objects in S3, Azure, GCS, SFTP and WebDAV                                                                                      |
| `write`     | 7     | ~6,100         | writing files, converting, reports, workbooks and SEPA transfer files                                                           |

Those totals are measured from the descriptions and schemas the server sends
(bytes divided by three), so they move a little as tools are documented. The
**Settings > Chat / Assistant > Assistant tools** list shows the current number
per tool. The assistant has four more tools that exist only inside the GUI and
have no MCP equivalent: `read_text` (in `core`), and `write_text`,
`edit_open_tab` and `create_chart` (in `write`).

Inside the assistant, a tool pointed at a database tab that holds only part of
its table does not download the rest. `run_sql`, `count_rows`, `read_table`,
`sample`, `profile`, `value_frequency`, `correlation`, `pivot`,
`resample_timeseries`, `rolling_window` and `quality_report` run on the server,
and most mark their answer with `"on_server": true`. Any other tool works on the
loaded rows, and its result carries a note saying so. See
[Chat Assistant](../../usage/chatbot.md#what-the-assistant-can-access).

## At-a-glance

The tools grouped the way `--mcp-tools` and `--mcp-without` name them
(see [Advertising fewer tools](../setup.md#advertising-fewer-tools)).

### `core`

Reading, schemas, counting, search, profiling, sql.

| Tool                                        | Group  | Purpose                                  | Mutates files? |
|---------------------------------------------|--------|------------------------------------------|----------------|
| **[`read_table`](read_table.md)**           | `core` | Load schema + rows from a file           | No             |
| **[`tail`](tail.md)**                       | `core` | Last N rows of a file                    | No             |
| **[`sample`](sample.md)**                   | `core` | Reproducible random N-row sample         | No             |
| **[`schema`](schema.md)**                   | `core` | Schema only (no rows)                    | No             |
| **[`list_tables`](list_tables.md)**         | `core` | List tables in a multi-table source      | No             |
| **[`count_rows`](count_rows.md)**           | `core` | Row count for a table                    | No             |
| **[`run_sql`](run_sql.md)**                 | `core` | DuckDB SQL against the file              | No *           |
| **[`profile`](profile.md)**                 | `core` | Per-column statistics (`SUMMARIZE`)      | No             |
| **[`value_frequency`](value_frequency.md)** | `core` | Per-column value counts                  | No             |
| **[`search`](search.md)**                   | `core` | Match cells across every column          | No             |
| **[`describe_file`](describe_file.md)**     | `core` | One-shot orientation snapshot            | No             |
| **[`grep_files`](grep_files.md)**           | `core` | Grep a value across files in a directory | No             |

### `quality`

Duplicates, outliers, pii, rules, correlations.

| Tool                                                        | Group     | Purpose                                         | Mutates files? |
|-------------------------------------------------------------|-----------|-------------------------------------------------|----------------|
| **[`find_duplicates`](find_duplicates.md)**                 | `quality` | Rows sharing key-column values                  | No             |
| **[`fuzzy_duplicates`](fuzzy_duplicates.md)**               | `quality` | Near-duplicate row clusters (fuzzy)             | No             |
| **[`validate_against_schema`](validate_against_schema.md)** | `quality` | Validate columns against a JSON Schema          | No             |
| **[`unique_columns`](unique_columns.md)**                   | `quality` | Unique columns / key candidates                 | No             |
| **[`correlation`](correlation.md)**                         | `quality` | Pairwise numeric correlation matrix             | No             |
| **[`compare_distributions`](compare_distributions.md)**     | `quality` | Whether two columns are shaped alike            | No             |
| **[`detect_pii`](detect_pii.md)**                           | `quality` | Find likely personal-data columns               | No             |
| **[`personal_data_map`](personal_data_map.md)** [^db]       | `quality` | Personal-data columns across many places        | No             |
| **[`detect_outliers`](detect_outliers.md)**                 | `quality` | Flag numeric outlier cells                      | No             |
| **[`check_rules`](check_rules.md)**                         | `quality` | Check values against a saved rules file         | No             |
| **[`check_references`](check_references.md)**               | `quality` | Whether keys in one table exist in another      | No             |
| **[`find_overlaps`](find_overlaps.md)**                     | `quality` | Rows whose time spans overlap inside a lane     | No             |
| **[`value_shapes`](value_shapes.md)**                       | `quality` | What a column's values look like, shapes folded | No             |
| **[`find_lookups`](find_lookups.md)**                       | `quality` | Columns that always follow another column       | No             |
| **[`quality_report`](quality_report.md)**                   | `quality` | What is missing or odd, column by column        | No             |

### `compare`

Schema and row differences, drift, merging versions.

| Tool                                        | Group     | Purpose                                            | Mutates files? |
|---------------------------------------------|-----------|----------------------------------------------------|----------------|
| **[`export_schema`](export_schema.md)**     | `compare` | Render the schema as DDL / model / struct          | No             |
| **[`compare_schemas`](compare_schemas.md)** | `compare` | Diff the column metadata of two files              | No             |
| **[`diff_tables`](diff_tables.md)**         | `compare` | Row-level diff of two files                        | No             |
| **[`compare_folders`](compare_folders.md)** | `compare` | Which files differ between two or more folders     | No             |
| **[`schema_drift`](schema_drift.md)**       | `compare` | Which files in a folder disagree about columns     | No             |
| **[`data_drift`](data_drift.md)**           | `compare` | How a dataset changed between two versions         | No             |
| **[`merge_tables`](merge_tables.md)**       | `compare` | Merge several edited versions of one table         | No             |
| **[`cell_history`](cell_history.md)**       | `compare` | The commits that changed one cell of a file in Git | No             |

### `combine`

Unions, joins, join keys, reconciling column names.

| Tool                                            | Group     | Purpose                                               | Mutates files?      |
|-------------------------------------------------|-----------|-------------------------------------------------------|---------------------|
| **[`suggest_join_keys`](suggest_join_keys.md)** | `combine` | Rank the column pairs that would join two tables      | No                  |
| **[`union_tables`](union_tables.md)**           | `combine` | Stack tables vertically                               | No                  |
| **[`join_tables`](join_tables.md)**             | `combine` | Join tables on key columns                            | No                  |
| **[`harmonise_schemas`](harmonise_schemas.md)** | `combine` | Rewrite a folder of files to one schema               | Writes into out_dir |
| **[`fuzzy_join`](fuzzy_join.md)**               | `combine` | Join on similarity rather than equality               | No                  |
| **[`diagnose_join`](diagnose_join.md)**         | `combine` | Why two key columns do not join                       | No                  |
| **[`spatial_join`](spatial_join.md)**           | `combine` | Join by location: containing polygon or nearest point | No                  |

### `reshape`

Pivot, resample, dedupe, impute, mask, forecast, seasonality, cohorts, funnels, RFM, bands, units, reference data.

| Tool                                                | Group     | Purpose                                                             | Mutates files?            |
|-----------------------------------------------------|-----------|---------------------------------------------------------------------|---------------------------|
| **[`pivot`](pivot.md)**                             | `reshape` | Reshape long <-> wide (PIVOT / UNPIVOT)                             | No                        |
| **[`resample_timeseries`](resample_timeseries.md)** | `reshape` | Group rows into time buckets and aggregate                          | No                        |
| **[`rolling_window`](rolling_window.md)**           | `reshape` | Rolling aggregate over the previous N rows                          | No                        |
| **[`transform_columns`](transform_columns.md)**     | `reshape` | Rename / cast / drop columns, write back                            | Writes the output path    |
| **[`anonymize`](anonymize.md)**                     | `reshape` | Mask / scramble columns, write the result                           | Writes the output path    |
| **[`pseudonymize`](pseudonymize.md)**               | `reshape` | Values into codes, with a key file that turns them back             | Writes the output path    |
| **[`restore_values`](restore_values.md)**           | `reshape` | Real values back in place of those codes                            | Writes the output path    |
| **[`hash_columns`](hash_columns.md)**               | `reshape` | Add a hash column (MD5 / SHA) over chosen columns                   | Writes the output path    |
| **[`calculate_column`](calculate_column.md)**       | `reshape` | Add a rank, running total or change column                          | Writes the output path    |
| **[`number_bands`](number_bands.md)**               | `reshape` | Numbers into bands, or bands back into numbers                      | No                        |
| **[`convert_units`](convert_units.md)**             | `reshape` | Measurements into another unit, as a new column                     | No                        |
| **[`reference_data`](reference_data.md)**           | `reshape` | Currency at the row's date, inflation, places and region keys       | No                        |
| **[`classify_rows`](classify_rows.md)**             | `reshape` | Label rows through TypeSafe AI's Jev (sends data)                   | Writes the output path    |
| **[`fill_missing`](fill_missing.md)**               | `reshape` | Impute empty cells in a column                                      | No                        |
| **[`drop_duplicates`](drop_duplicates.md)**         | `reshape` | Remove duplicate rows                                               | No                        |
| **[`partition_table`](partition_table.md)**         | `reshape` | One file per distinct column value                                  | Writes one file per group |
| **[`apply_recipe`](apply_recipe.md)**               | `reshape` | Replay a recipe recorded in the GUI on a table                      | No                        |
| **[`generate_test_data`](generate_test_data.md)**   | `reshape` | Test data shaped like one or more real tables                       | No                        |
| **[`forecast`](forecast.md)**                       | `reshape` | Holt-Winters forecast of one column, with ranges                    | No                        |
| **[`seasonality`](seasonality.md)**                 | `reshape` | Trend, repeating pattern and rest of one column                     | No                        |
| **[`cohort_table`](cohort_table.md)**               | `reshape` | Cohort retention or sums by first period                            | No                        |
| **[`funnel`](funnel.md)**                           | `reshape` | People per step of a funnel, and where they drop out                | No                        |
| **[`rfm_segments`](rfm_segments.md)**               | `reshape` | Customer segments: recency, frequency and monetary marks and a name | No                        |

### `databases`

Live database connections, apis, their tables and queries.

| Tool                                                      | Group       | Purpose                                         | Mutates files?              |
|-----------------------------------------------------------|-------------|-------------------------------------------------|-----------------------------|
| **[`sync_sql`](sync_sql.md)**                             | `databases` | SQL that would make a server table match a file | No                          |
| **[`list_db_connections`](list_db_connections.md)** [^db] | `databases` | List saved live-database connections            | No                          |
| **[`list_libraries`](list_libraries.md)**                 | `databases` | List saved libraries and how a query names them | No                          |
| **[`list_db_tables`](list_db_tables.md)** [^db]           | `databases` | List schemas / tables on a live connection      | No                          |
| **[`db_relationships`](db_relationships.md)** [^db]       | `databases` | Foreign keys a live database declares           | No                          |
| **[`database_overview`](database_overview.md)** [^db]     | `databases` | Every table and column, from the catalogue      | No                          |
| **[`search_sources`](search_sources.md)** [^db]           | `databases` | Find text across databases, buckets and folders | No                          |
| **[`query_db`](query_db.md)** [^db]                       | `databases` | Run SQL on a live database server               | Mutations need Allow writes |
| **[`list_api_connections`](list_api_connections.md)**     | `databases` | List saved REST/JSON API endpoints              | No                          |
| **[`query_api`](query_api.md)**                           | `databases` | Read a saved API endpoint as a table            | No                          |
| **[`write_db_table`](write_db_table.md)** [^db]           | `databases` | Write a table into a live database              | Yes (server table)          |
| **[`copy_db_table`](copy_db_table.md)** [^db]             | `databases` | Copy a table server-to-server through DuckDB    | Yes (target server table)   |
| **[`export_db_tables`](export_db_tables.md)**             | `databases` | Export a schema's tables to files, streamed     | Yes (files)                 |

### `cloud`

Objects in s3, azure, gcs, sftp and webdav.

| Tool                                    | Group   | Purpose                                           | Mutates files? |
|-----------------------------------------|---------|---------------------------------------------------|----------------|
| **[`list_objects`](list_objects.md)**   | `cloud` | List a cloud bucket folder (S3/Azure/GCS)         | No             |
| **[`copy_object`](copy_object.md)**     | `cloud` | Copy a cloud object or folder to another location | Yes            |
| **[`move_object`](move_object.md)**     | `cloud` | Move a cloud object or folder (copy, then delete) | Yes            |
| **[`delete_object`](delete_object.md)** | `cloud` | Delete a cloud object or folder                   | Yes            |

### `write`

Writing files, converting, reports and workbooks.

| Tool                                      | Group   | Purpose                                                 | Mutates files?                  |
|-------------------------------------------|---------|---------------------------------------------------------|---------------------------------|
| **[`convert`](convert.md)**               | `write` | Write a file in a different format                      | Writes only the new output path |
| **[`batch_convert`](batch_convert.md)**   | `write` | Convert many files into one format                      | Yes                             |
| **[`write_table`](write_table.md)**       | `write` | Write inline rows to a new file                         | Writes/replaces the output path |
| **[`edit_table`](edit_table.md)**         | `write` | Add columns / set cells / insert / delete rows in place | Yes (edits the file)            |
| **[`create_report`](create_report.md)**   | `write` | Write a self-contained HTML profiling report            | Writes the output path          |
| **[`write_workbook`](write_workbook.md)** | `write` | Write several tables into one .xlsx workbook            | Writes the output path          |
| **[`sepa_transfer`](sepa_transfer.md)**   | `write` | Write rows as a SEPA credit transfer file               | Writes the output path          |

[^db]: The live-database tools work on the connections saved under
    **Settings -> Databases** (loaded once at server startup) and are
    described in [Database Connections](../../usage/database-connections.md).
    Every write is additionally gated on the connection's own
    **Allow writes** switch. On Trino, Snowflake, Databricks and BigQuery, which
    have a catalog level above the schema, `list_db_tables` and
    `write_db_table` take a `catalog` parameter and `copy_db_table` takes
    `source_catalog` and `target_catalog`; `list_db_tables` without a
    catalog returns the catalog list itself.

\* `run_sql` accepts mutation queries (`INSERT` / `UPDATE` / `DELETE`)
but the in-memory DuckDB connection is discarded at the end of the
call. Changes are not persisted back to the file, and the next tool
call sees the original on-disk contents again. The mutation result
is only useful for "what would this query produce?" probes.

## Common parameters

All tools share two parameter conventions:

- `path` is required. Absolute or working-directory-relative
  path to the file. Octa parses based on the file extension.
  A local **folder** is one table: a Delta, Iceberg or Lance table, or a
  folder of Parquet, CSV or JSON Lines files read in file name order.
  Files of another format are left out, and the answer lists them in
  `files_left_out` (see [Limits and truncation](../limits-and-truncation.md)).
  A **cloud URL** (`s3://bucket/key`, `az://container/key`, `gs://bucket/key`,
  `sftp://user@host/path`, `davs://host/path`, `hf://datasets/owner/name/path`) is also accepted: the object is downloaded to a temporary file and read as
  usual. The MCP/CLI server authenticates with **ambient credentials** (AWS_*
  env vars, a cached SSO session, Azure CLI login, or Google
  application-default credentials); Azure also needs `AZURE_STORAGE_ACCOUNT`.
  Use [`list_objects`](list_objects.md) to browse a bucket first.
  **Writing** to a cloud URL works too: the write tools (`write_table`,
  `convert`, `transform_columns`, `anonymize`, `pseudonymize`, `restore_values`, `hash_columns`, `calculate_column`, `classify_rows`, `run_sql` with `write_to`)
  accept a cloud URL as their output, building the file locally and uploading
  it. They use the same ambient credentials; run the server with
  `--mcp-read-only` to drop all write tools.
- `table` *(optional)*: for multi-table sources (SQLite,
  DuckDB, GeoPackage), pick a specific table. Omit for
  single-table formats. If you don't know the available tables,
  call [`list_tables`](list_tables.md) first.

Row-returning tools (`read_table`, `tail`, `sample`, `run_sql`,
`find_duplicates`, `search`, `diff_tables`) also share:

- `limit` *(optional)*: maximum rows / hits to return.
    - Omit → use the server's configured default (1000 unless changed
      under **Settings → MCP**).
    - `0` → unlimited (returns every row, so be careful with big
      files).
    - Any positive integer → that many rows max.

## Response shape

Tools return JSON content. The shape varies by tool (see each tool
page for the specifics), but result-bearing tools always include
these envelope fields:

| Field                  | Type | Meaning                                                                                              |
|------------------------|------|------------------------------------------------------------------------------------------------------|
| `truncated`            | bool | True when more rows existed than were returned                                                       |
| `total_rows_available` | int  | Total rows in the source (when known cheaply)                                                        |
| `cell_truncated`       | bool | True when at least one cell was replaced with a `[truncated: …]` marker due to the per-cell byte cap |

These flags let an AI client know when to ask for more, e.g. if
`truncated: true` and `total_rows_available: 50000`, the model can
re-call with `limit: 0` (or a higher limit) when the user asks for
"all of them."

## Error handling

Errors come back as MCP `tool error` responses with a message and
an error code:

| Code             | Meaning                                                         |
|------------------|-----------------------------------------------------------------|
| `invalid_params` | The arguments couldn't be parsed or the file couldn't be opened |
| `internal_error` | Unexpected failure inside the tool's logic (rare)               |

Friendly examples:

```json
{ "error": { "code": "invalid_params", "message": "read failed: no reader available for /tmp/data.unknown" }}
{ "error": { "code": "invalid_params", "message": "run_sql failed: syntax error at \"FOO\"" }}
{ "error": { "code": "invalid_params", "message": "convert failed: format SAS does not support writing" }}
```

The model sees the error and (in practice) usually responds with a
clarifying question or corrected call.

## See also

- Each tool page for input schema + worked examples.
- [Limits & truncation](../limits-and-truncation.md) for how
  `truncated` and `cell_truncated` are computed.
- [Examples](../examples.md) for end-to-end prompts that exercise
  the tools.
