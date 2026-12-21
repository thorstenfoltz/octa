# `run_sql`

Run a DuckDB SQL query against one or more files. The primary file
is loaded and registered as a table called `data`; your query
runs against it.

Additional files can be registered as workspace tables via
`extra_tables` and whole DuckDB / SQLite databases can be `ATTACH`-ed
via `attach`, so the same call can JOIN across formats. The SELECT
result can also be written back to a DuckDB or SQLite file via
`write_to` instead of being returned.

## When to use

- Filtering ("rows where amount > 1000").
- Aggregations ("total amount per region", "median order size").
- Window functions, joins to other DuckDB-accessible sources, etc.
- Multi-source JOINs across formats (Parquet + CSV + SQLite, etc.).
- Persisting the result back into a DuckDB schema or a SQLite table.
- Most "find me X in this file" prompts.

For raw schema discovery, [`schema`](schema.md) is cheaper. For
"read every row" with no filtering,
[`read_table`](read_table.md) is cleaner, since the SQL overhead
isn't free.

## Input schema

| Parameter      | Type     | Required?         | Default               | Description                                                                                                                                                               |
|----------------|----------|-------------------|-----------------------|---------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| `path`         | string   | unless `open_tab` | (no default)          | Path to the primary file (registered as `data`).                                                                                                                          |
| `open_tab`     | string   | no                | (none)                | Use an open GUI tab as `data` instead of a file: the tab's name, or `@active`. Assistant only. See [On a database tab](#on-a-database-tab).                               |
| `query`        | string   | yes               | (no default)          | SQL query. Always reference the primary file as `data`.                                                                                                                   |
| `limit`        | int      | no                | server default (1000) | Maximum rows to return in the response. `0` = unlimited.                                                                                                                  |
| `table`        | string   | no                | (no default)          | For multi-table sources, the specific table to expose as `data`.                                                                                                          |
| `unlimited`    | bool     | no                | `false`               | Lift the 2,000,000-row file-loader cap so the query sees every row in every loaded file. Combine with `limit: 0` for full output.                                         |
| `extra_tables` | object[] | no                | `[]`                  | Additional tables to register before the query. Each entry: `{ "name": "...", "path": "...", "table": null }`. `name` is sanitised to a valid SQL identifier.             |
| `attach`       | object[] | no                | `[]`                  | Databases to `ATTACH` throughout the call. Each entry: `{ "alias": "...", "path": "..." }`. `.duckdb` / `.ddb` selects DuckDB; everything else (`.sqlite`, `.db`) SQLite. |
| `write_to`     | object   | no                | (none)                | When set, the SELECT result is written to a DuckDB or SQLite file instead of being returned. See [Write-back](#write-back) below.                                         |
| `explain`      | bool     | no                | `false`               | Return the query plan instead of the rows (see [Explain](#explain)). Refused together with `write_to`.                                                                    |

## Response shape

For **SELECT** queries:

```json
{
  "kind": "select",
  "result": {
    "schema": [{ "name": "<col>", "type": "<type>" }, …],
    "rows": [[<v>, <v>, …], …],
    "row_count": <n>,
    "truncated": <bool>,
    "total_rows_available": <n>,
    "cell_truncated": <bool>
  }
}
```

`type` is the type DuckDB gave the column (`Int64`, `Decimal128(9, 2)`,
`Date32`, ...), and numbers arrive as JSON numbers. Lists, structs and other
types without a cell of their own are text.

For **mutation** queries (INSERT / UPDATE / DELETE):

```json
{
  "kind": "mutation",
  "affected": <n>,
  "result": {
    "schema": [...],
    "rows": [...],   // post-mutation contents of `data`
    ...
  }
}
```

A `CREATE TABLE` / `CREATE VIEW` that adds one table to the workspace is a
mutation whose `result` holds **that table's rows** rather than `data`, with
its declared column types, and the response carries `"created": "<name>"`.
The table is dropped from the workspace again after it is read, so a later
call cannot query it: it is not a way to keep state between calls.

For calls with **`write_to`**:

```json
{
  "kind": "write_back",
  "rows_written": <n>,
  "created_schema": <bool>,
  "target": "/path/to/db.duckdb | schema.table"
}
```

Saved [libraries](../../usage/libraries.md) always work here: the app's
**Libraries** button exists because its queries can also run on a server,
and `run_sql` always runs on local DuckDB. When the query names saved
libraries, the answer can carry two more fields: `library_notes`, one line per library
that could not be used (also put in front of the error when the query
then fails), and `grouped_on_server`, the tables a SELECT of the query
counted and grouped on their own server, so only its result was fetched
(see [Counting and grouping run on the server](../../usage/libraries.md#counting-and-grouping-run-on-the-server)).

A table holding two columns whose names differ only in capitals A to Z
(`Name` and `name`, or `v` twice) gives the later one the next free number in
SQL, and the answer lists each as
`"renamed_columns": [{"table": "data", "column": "name", "sql_name": "name_2"}]`.
Write `name_2` in the query. See
[Two columns with one name](../../usage/sql.md#two-columns-with-one-name).

!!! warning "Mutations don't persist"

    The in-memory DuckDB connection is created fresh per call and
    discarded at the end. **Mutations don't write back to the file**,
    and the mutated state isn't visible to any subsequent tool call:
    [`convert`](convert.md), [`read_table`](read_table.md), and
    follow-up `run_sql` calls all re-read the original file from disk.
    The post-mutation rows are returned only so you can inspect the
    effect of the query.

    Practical takeaway: do not expect a mutation to change your file. Use
    mutations only for "what would the result look like if I did this" probes.

    That covers `data` and the other registered tables. DuckDB's own file
    statements are different: on a plain server `COPY ... TO` does write a file.
    See [Who may touch the disk](#who-may-touch-the-disk).

## Example calls

### Filter rows

```json
{
  "name": "run_sql",
  "arguments": {
    "path": "/tmp/users.parquet",
    "query": "SELECT email, country FROM data WHERE active = true LIMIT 50"
  }
}
```

### Aggregation

```json
{
  "name": "run_sql",
  "arguments": {
    "path": "/tmp/sales.csv",
    "query": "SELECT region, SUM(amount) AS total FROM data GROUP BY region ORDER BY total DESC"
  }
}
```

### Count rows on a Parquet file

```json
{
  "name": "run_sql",
  "arguments": {
    "path": "/tmp/events-2024.parquet",
    "query": "SELECT count(*) FROM data"
  }
}
```

Note: `data` is the in-memory snapshot Octa loaded through its
streaming reader, which honours the initial-load cap. On files that exceed the cap,
`SELECT count(*) FROM data` returns the **loaded** count, not the
file count, the same limitation as [`count_rows`](count_rows.md).
Pass `unlimited: true` to lift the cap for this call so the query
operates on every row:

```json
{
  "name": "run_sql",
  "arguments": {
    "path": "/tmp/events-2024.parquet",
    "query": "SELECT count(*) FROM data",
    "unlimited": true
  }
}
```

Parquet files with very many row groups (> 32,767) fall back to a
DuckDB-backed reader automatically.

### Querying a specific table in a database

```json
{
  "name": "run_sql",
  "arguments": {
    "path": "/data/app.sqlite",
    "table": "users",
    "query": "SELECT country, COUNT(*) AS n FROM data GROUP BY country ORDER BY n DESC LIMIT 10"
  }
}
```

### JOIN across formats with `extra_tables`

Register one or more extra files into the same DuckDB connection
that hosts `data`, then JOIN them in the query. The chosen `name`
is sanitised to a valid SQL identifier (lowercased, non-alphanumeric
characters replaced with `_`).

```json
{
  "name": "run_sql",
  "arguments": {
    "path": "/tmp/sales.parquet",
    "extra_tables": [
      { "name": "customers", "path": "/tmp/customers.csv" }
    ],
    "query": "SELECT c.name, SUM(s.amount) AS total FROM data s JOIN customers c ON s.cid = c.cid GROUP BY c.name ORDER BY total DESC"
  }
}
```

For multi-table sources (SQLite / DuckDB / Excel / ODS), set
`extra_tables[*].table` to pick the inner table, or use `attach`
instead so every inner table is reachable in one shot.

### ATTACH a database with `attach`

Each `attach` entry runs DuckDB's `ATTACH` against the target file.
Every table inside is queryable as `alias.schema.tbl` (DuckDB) or
`alias.tbl` (SQLite through DuckDB's `sqlite` add-on, downloaded on first
use). Without it every table is loaded under a name like `alias__table`.
A table that cannot be loaded that way is left out, and the answer lists it
as `"tables_left_out": [{"attachment": "shop", "table": "ghost", "reason": "..."}]`;
when the query fails, the error names it too.

```json
{
  "name": "run_sql",
  "arguments": {
    "path": "/tmp/sales.parquet",
    "attach": [
      { "alias": "wh", "path": "/tmp/warehouse.duckdb" }
    ],
    "query": "SELECT count(*) FROM data d JOIN wh.main.products p ON d.cid = p.cid"
  }
}
```

### Write-back

`write_to` persists the SELECT result to a DuckDB or SQLite file
instead of returning rows. The target file is created if missing.

```json
{
  "name": "run_sql",
  "arguments": {
    "path": "/tmp/sales.parquet",
    "query": "SELECT region, SUM(amount) AS total FROM data GROUP BY region",
    "write_to": {
      "path": "/tmp/analytics.duckdb",
      "schema": "reports",
      "table": "q4_summary",
      "mode": "create",
      "create_schema_if_missing": true
    }
  }
}
```

Fields:

| Field                      | Type   | Required? | Default  | Meaning                                                                                                         |
|----------------------------|--------|-----------|----------|-----------------------------------------------------------------------------------------------------------------|
| `path`                     | string | yes       | -        | Target DuckDB or SQLite file. Extension picks the kind (`.duckdb` / `.ddb` → DuckDB; everything else → SQLite). |
| `table`                    | string | yes       | -        | Target table name.                                                                                              |
| `schema`                   | string | no        | `null`   | Target schema (DuckDB only). `null` writes to `main`. SQLite has no schemas; pass `null` or `"main"`.           |
| `mode`                     | string | no        | `create` | `create` (errors if table exists), `replace` (drop + recreate), or `append` (`INSERT` into existing).           |
| `create_schema_if_missing` | bool   | no        | `false`  | When `true` and the target schema doesn't exist, create it (DuckDB only; ignored for SQLite).                   |

SQLite writes go through `rusqlite` directly, so they need no add-on.

A DuckDB target takes every row of the result. A SQLite target or a plain file
takes at most the initial-load row cap (2,000,000 by default). When rows stay
behind the file is still written, and the response says so:

```json
{
  "kind": "write_back",
  "rows_written": 2000000,
  "target": "/tmp/out.csv",
  "initial_load_capped": true,
  "initial_load_note": "Only the first 2000000 rows were written. The result has more, and the initial-load row limit stopped it. Run this again with `unlimited: true` to write them all."
}
```

The same two fields appear when `data` itself holds only part of its source, on
any target, and when the result of a database tab reaches the limit. A result that
only just fits gets neither, except on a database tab, where Octa cannot look one
row further and the note says the result may hold more.

### DESCRIBE / EXPLAIN

DuckDB's `DESCRIBE` is useful for schema discovery from inside SQL:

```json
{
  "name": "run_sql",
  "arguments": {
    "path": "/tmp/messy.parquet",
    "query": "DESCRIBE data"
  }
}
```

## Explain

Pass `explain: true` to get the query plan instead of the rows. DuckDB
plans the query; nothing runs. For `SELECT region, sum(amount) FROM data WHERE amount > 1 GROUP BY region
ORDER BY 2 DESC`:

```json
{
  "kind": "explain",
  "steps": [
    { "depth": 0, "step": "sort", "label": "Sort", "table": null,
      "estimated_rows": null, "detail": "Order By: sum(amount) DESC", "server_name": "ORDER_BY" },
    { "depth": 1, "step": "group", "label": "Group", "table": null,
      "estimated_rows": 0.0, "detail": "Groups: #0; Aggregates: sum_no_overflow(#1)",
      "server_name": "HASH_GROUP_BY" },
    { "depth": 2, "step": "read_table", "label": "Read whole table", "table": "data",
      "estimated_rows": 1.0, "detail": "Filters: amount>1", "server_name": "SEQ_SCAN" }
  ],
  "plain": "1. Read whole table: data, ~1 rows\n2. Group, ~0 rows\n3. Sort\n",
  "server_text": "the plan as DuckDB printed it"
}
```

`step` is a stable id, one of `read_table`, `read_index`, `join_hash`,
`join_nested_loop`, `join_merge`, `join`, `group`, `sort`, `top_n`,
`filter`, `limit`, `union`, `window`, `distinct` and `other` (a step Octa
has no plain name for; `server_name` says what it is). `label` is the same
step in plain English, `server_name` the engine's own name for it.
`plain` is the plan in plain words, numbered in the order the engine works
through it; steps with no plain name are left out there, `steps` keeps
every one.

`explain` is refused together with `write_to`. Nothing is executed.

## What's available

The full DuckDB SQL surface (as exposed by the bundled DuckDB
library):

- All standard SQL features (SELECT / FROM / WHERE / GROUP BY /
  HAVING / ORDER BY / LIMIT).
- Common Table Expressions (CTEs / `WITH … AS`).
- Window functions (`ROW_NUMBER()`, `RANK()`, `LAG()`, percentiles).
- JSON functions (`json_extract`, `unnest`, …).
- Date / time / string functions.
- Regex functions.
- PIVOT / UNPIVOT.
- DESCRIBE / EXPLAIN.

## Who may touch the disk

`query` is SQL the caller wrote, and DuckDB SQL reaches files by itself:
`COPY ... TO` writes one, `read_csv` reads any, `ATTACH` opens a database. What
that SQL may do depends on where it runs:

| Running on                              | It reads                                    | It writes                                               |
|-----------------------------------------|---------------------------------------------|---------------------------------------------------------|
| `octa --mcp`                            | Any file the server's user can read         | Any file, through `COPY ... TO`, `ATTACH` or `write_to` |
| `octa --mcp --mcp-read-only`            | Only `path`, `extra_tables` and `attach`    | Nothing. `write_to` is refused                          |
| The assistant, without **Allow writes** | Only what it was given, from your open tabs | Nothing. `write_to` is refused                          |
| The assistant, with **Allow writes**    | Only what it was given, from your open tabs | Only through `write_to`                                 |

A plain server stays open on purpose, because its client is trusted. In the
other three the lock goes on after the tables are registered and before anything
runs, so it does not depend on how a statement starts: `SELECT 1; COPY ...` is
refused as well, with DuckDB's permission error, and SQL cannot lift the lock
again. A statement that plainly changes data gets Octa's own refusal first when
writes are off.

On every one of them, the plain server included, the session leaves out the
credentials DuckDB keeps on this computer (`CREATE PERSISTENT SECRET`, in
`~/.duckdb/stored_secrets`): a query's own `read_parquet('s3://...')` or
`COPY ... TO 'gs://...'` gets no keys made in DuckDB's command line.

A query the assistant saves through `write_to` runs under the lock as well. Saving
into a DuckDB or SQLite file, it runs first with an empty scratch database as its
only way out, and Octa's own SQL then copies the result to the target. So the
query cannot read other files, and it cannot see or change what the target already
holds. The scratch database passes through the system's temp folder, so saving a
very large result needs room there.

## On a database tab

Inside the assistant, `open_tab` can name a database tab that holds only part of
its table. The query then runs on that server, in the server's own SQL, and the
table is never downloaded:

- `data` is the tab's table. `extra_tables` may name other tabs on the same
  connection, and `attach` is refused, since it opens local files.
- Only reads run on this path, whatever the profile or the connection allow.
  [`query_db`](query_db.md) is the tool that changes data, under its own gates.
- Only the rows the response returns are fetched, so aggregate in the SQL to cover
  a large table. A cut result has `total_rows_available: null` and a `note`.
- The response carries `"on_server": true`, and `explain` shows the server's plan.
- With `write_to`, the server's result is read in full, up to the initial-load
  row cap, and written the usual way. A result that reaches the cap carries
  `initial_load_capped: true` and an `initial_load_note`.

A tab with unsaved edits, or with **Run analyses on the database** switched off,
answers from its loaded rows instead. See
[Chat Assistant](../../usage/chatbot.md#what-the-assistant-can-access).

## Notes

- Identifiers with spaces or special characters need to be
  double-quoted: `"My Column"`. Octa's column registration uses
  this convention to keep weird names round-tripping cleanly.
- Errors come back as `invalid_params` with a DuckDB-formatted
  message.
- A query that returns zero rows is reported with `row_count: 0`
  and an empty `rows` array, not an error.
- Columns in two time zones compare by the clocks they show, not by the
  moment, so 07:00 in a UTC column and 09:00 in a Berlin column differ in
  summer. `sql_by_moment = true` in `settings.toml` changes that for every
  query, see
  [Two time zones in one query](../../usage/sql.md#two-time-zones-in-one-query).
  [`join_tables`](join_tables.md) matches by the moment.

## See also

- In the app: [Libraries](../../usage/libraries.md); the saved libraries
  are there by name in every call, see [`list_libraries`](list_libraries.md).
- [Limits & truncation](../limits-and-truncation.md) covers
  `truncated` / `total_rows_available` semantics.
- [`read_table`](read_table.md) is for when you want everything,
  no filtering.
- [Examples](../examples.md) has SQL-heavy worked prompts.
- In the app: [SQL Panel](../../usage/sql.md)
- Command line: [`octa --sql`](../../cli/sql.md)
