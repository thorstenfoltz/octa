# `read_table`

Read a tabular data file and return both the column schema and the
rows. This is the workhorse tool: most prompts that involve "look at
this file" end up calling `read_table`.

## When to use

Use `read_table` when you want to give Claude the actual data, not
just metadata. For peek-only operations, [`schema`](schema.md) and
[`count_rows`](count_rows.md) are cheaper.

For multi-table sources (SQLite, DuckDB, GeoPackage, PDF), call
[`list_tables`](list_tables.md) first to discover available tables,
then pass `table` here.

Tables on scanned PDF pages and in pictures (PNG, JPEG, WebP, TIFF) are
read by [text recognition](../../usage/text-recognition.md). Until
[`octa --download-ocr-models`](../../cli/ocr-models.md) has run once, such
a file is refused with that advice. A PDF with tables on its other pages is
read without its scanned ones, and the answer's `scanned_pages_note` names
the pages that were not read, or that were read from pictures.

An Excel sheet is read whole, the rows and columns Excel hides included,
and a merged cell's value repeats in every cell it covers. The answer's
`layout_note` says what Excel hides: rows, columns, sheets. See
[Hidden rows and merged cells](../../usage/hidden-and-merged-cells.md).

A CSV or TSV row with more values than the header has names keeps them in
columns added after the file's own (`column_3`, ...), as Excel does, and
`layout_note` says how many rows held more and names those columns.

When the file is damaged or cut short but still opens, `damage_note` says what
is wrong with it. Every tool that reads a file does the same. See
[Damaged files](../../usage/damaged-files.md).

## Input schema

| Parameter   | Type   | Required? | Default               | Description                                                                                                    |
|-------------|--------|-----------|-----------------------|----------------------------------------------------------------------------------------------------------------|
| `path`      | string | no\*      | (no default)          | Absolute or working-directory-relative path to the file                                                        |
| `open_tab`  | string | no        | (no default)          | Use an open GUI tab instead (name, or `@active`). Only in the Assistant: under `--mcp` there are no open tabs. |
| `limit`     | int    | no        | server default (1000) | Maximum rows to return in the response. `0` means unlimited                                                    |
| `table`     | string | no        | (no default)          | Specific table to read for multi-table sources                                                                 |
| `unlimited` | bool   | no        | `false`               | Lift the 2,000,000-row file-loader cap so every row is read from disk. Use with `limit: 0`                     |
| `sort`      | array  | no        | none                  | Sort before `limit` cuts: `[{column, descending, order}]`, first key first                                     |
| `natural`   | bool   | no        | `false`               | Sort text naturally (`file2` before `file10`). Default letter order                                            |

\* `path` or `open_tab` is required.

Rows are sorted before `limit` takes the first ones, so `sort` plus
`limit` gives the top N. On an open tab only the response is sorted,
never the tab. A column the table does not have is refused with a
message naming it. A file that is read page by page (a big Parquet or
CSV) sorts by one column, letter by letter, in the usual order; for more,
use [`run_sql`](run_sql.md).

`order` lists a column's values in the order wanted, for values with an
order of their own (`["Low", "Medium", "High"]`, weekdays): they are
matched ignoring case, values not listed come after them in the usual
order, and `descending` reverses the list. The same as
[Sort by your own order](../../usage/table-view.md#sort-by-your-own-order) in the app.

## Response shape

```json
{
  "schema": [
    { "name": "<column>", "type": "<arrow_type>" },
    …
  ],
  "rows": [
    [<v>, <v>, …],
    …
  ],
  "row_count": <n>,
  "truncated": <bool>,
  "total_rows_available": <n>,
  "cell_truncated": <bool>
}
```

The `rows` are an array of arrays (positional, matching the order of
`schema`). Cells are JSON-typed: integers and floats keep their
native JSON types; strings, dates, datetimes are JSON strings; binary
cells are hex-encoded strings; nulls are `null`.

## Example calls

### Basic read

```json
{
  "method": "tools/call",
  "params": {
    "name": "read_table",
    "arguments": {
      "path": "/tmp/sales.parquet"
    }
  }
}
```

Response (abbreviated):

```json
{
  "schema": [
    { "name": "region", "type": "Utf8" },
    { "name": "amount", "type": "Float64" }
  ],
  "rows": [
    ["EU", 1245.50],
    ["US", 89.00],
    ["APAC", 2100.00]
  ],
  "row_count": 1000,
  "truncated": true,
  "total_rows_available": 47832,
  "cell_truncated": false
}
```

### Read a specific table from a SQLite database

```json
{
  "name": "read_table",
  "arguments": {
    "path": "/data/app.sqlite",
    "table": "users",
    "limit": 100
  }
}
```

### Unlimited (every row)

There are two caps to lift, in two different places:

- `limit` controls how many rows the *response* JSON carries
  (default 1000). `limit: 0` removes that ceiling.
- `unlimited: true` controls how many rows the *file loader* reads
  off disk (default 2,000,000 for streaming formats). Without it,
  the response can never contain more rows than the file loader
  actually loaded, so `limit: 0` alone tops out at 2 Million.

Combine both to truly read every row, after checking the file isn't
multi-GB:

```json
{
  "name": "read_table",
  "arguments": {
    "path": "/tmp/small.csv",
    "limit": 0,
    "unlimited": true
  }
}
```

The defaults exist exactly because dumping every row of every file
through stdio scales badly. Default to staying inside the caps; opt
out only when the user has a real need.

## Behaviour for specific formats

| Format                                 | Notes                                                                                                                                                                                         |
|----------------------------------------|-----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| Parquet, CSV, TSV                      | Streaming readers: load the first 2 M rows (the server's initial-load cap, lifted by `unlimited: true`), then truncate to `limit`. Parquet files with > 32,767 row groups fall back to DuckDB |
| SQLite / DuckDB / GeoPackage           | Multi-table: pass `table` to pick. Default reads the first table                                                                                                                              |
| Excel / SPSS / Stata / SAS / RDS / DBF | Full file load; `limit` truncates after the read                                                                                                                                              |
| SAS transport / QVD                    | A transport file with several datasets is multi-table: pass `table`. Else a full file load                                                                                                    |
| Microsoft Access                       | Multi-table: pass `table` to pick, [`list_tables`](list_tables.md) names them. Read-only                                                                                                      |
| NetCDF                                 | Same; full load + truncate                                                                                                                                                                    |
| HDF5                                   | Every dataset is a table named by its path (`/sensors/temperature`): pass `table`, [`list_tables`](list_tables.md) names them; without it the first that reads                                |
| MATLAB                                 | Every variable is a table: pass `table`, [`list_tables`](list_tables.md) names them                                                                                                           |
| EPUB                                   | Returns the paragraph table: `chapter`, `paragraph`, `text`                                                                                                                                   |
| GeoJSON                                | Returns one row per feature with WKT in `__geometry`                                                                                                                                          |

## See also

- [Limits & truncation](../limits-and-truncation.md) explains what
  `truncated` and `cell_truncated` mean in practice.
- [`schema`](schema.md) is a schema-only call when rows aren't
  needed.
- [`run_sql`](run_sql.md) is for filtered or aggregated results.
- Command line: [`octa --head`](../../cli/head.md)
- In the app: [Hidden rows and merged cells](../../usage/hidden-and-merged-cells.md)
