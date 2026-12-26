# `edit_table`

Edit an existing tabular file in place: add computed columns, set individual
cells, insert rows, delete rows, and drop columns, then save back through the
file's native writer. With `output_path` the result goes to another file and
the source stays as it was.

## When to use

- "Fix the value in row 3 of the `status` column."
- "Add these two rows to the table."
- "Delete rows 10 and 11."
- "Add a `running_total` column = `SUM(amount) OVER (ORDER BY id)`."
- "Drop the `notes` and `internal_id` columns."

For writing a brand-new file from inline data, use
[`write_table`](write_table.md). `edit_table` can **add** columns (see
`add_column`) and **drop** columns (see `drop_column`); to rename or retype
columns use [`transform_columns`](transform_columns.md).

!!! note "Column changes in database files"
    Adding or removing a column on a DuckDB, SQLite, or GeoPackage file is a
    **schema change**. It is refused while **Refuse column changes in database files**
    (Settings > Databases) is on (the MCP server reads `write_protection`
    once at startup; restart after changing it). Adding a column to a plain file format (CSV, Parquet, ...) is always
    allowed.

## Input schema

| Parameter     | Type   | Required? | Default      | Description                                                                    |
|---------------|--------|-----------|--------------|--------------------------------------------------------------------------------|
| `path`        | string | yes       | (no default) | File to edit, in place                                                         |
| `open_tab`    | string | no        | (no default) | Reserved: an open GUI tab is refused with an error here. Use `path`.           |
| `table`       | string | no        | (no default) | For multi-table sources (SQLite, DuckDB, GeoPackage, Excel), which table       |
| `set`         | array  | no        | `[]`         | Cell edits: `{ "row": int, "col": int \| string, "value": any }`               |
| `insert_rows` | array  | no        | `[]`         | Rows to insert: `{ "at"?: int, "values": [...] }`                              |
| `delete_rows` | array  | no        | `[]`         | 0-based row indices to delete                                                  |
| `add_column`  | array  | no        | `[]`         | Columns to append: `{ "name": string, "expression": string }`                  |
| `drop_column` | array  | no        | `[]`         | Columns to remove, each a 0-based index or a column name                       |
| `output_path` | string | no        | `path`       | Write the result here instead, leaving `path` untouched                        |
| `unlimited`   | bool   | no        | `false`      | Load the whole file before editing (and rewrite it in full for non-DB formats) |

- `set[].col` is either a 0-based column **index** or a column **name**.
- `set[].row` and `delete_rows[]` are 0-based indices into the loaded rows.
- `insert_rows[].at` is the 0-based insertion index; omit it to append at
  the end. Rows with the same `at` go in as one block, in the order given.
  `values` line up positionally with the columns.
- Cell values are coerced to the target column's type, the same way
  [`write_table`](write_table.md) coerces them.
- `add_column[].expression` is a DuckDB SQL expression evaluated per row
  against the loaded table, either scalar (`v * 2`) or a window function
  (`AVG(v) OVER (ORDER BY id ROWS BETWEEN 6 PRECEDING AND CURRENT ROW)`).
  It sees only that table, as `data`: on any server it cannot read or write
  another file, so use [`run_sql`](run_sql.md) to bring in a second one.

- `output_path` takes any writable file format, chosen by its extension, or a
  cloud URL. A database file is not a valid target there: to edit one, leave
  `output_path` out. Writing elsewhere is no column change to the source, so
  **Refuse column changes in database files** does not stop a column dropped
  from a database table on its way into a CSV.

- `drop_column[]` entries are column indices or names. Columns are dropped
  **last** (see the order below), so every other op still refers to the
  file's original columns. You cannot drop every column.

Operations are applied in a fixed order regardless of how you list them:
columns are added first, then rows are inserted, then cells are set, then
rows are deleted (highest index first, so lower indices stay valid), then
columns are dropped (highest index first).

A CSV or TSV is written back the way it was: same separator, same decimal
mark, same character set, with or without a byte order mark. A new value its
character set cannot store fails the call and leaves the file as it was. Write
the file as UTF-8 first (see [`convert`](convert.md)), then edit that one.

## Response shape

```json
{
  "columns_added": <n>,
  "cells_set": <n>,
  "rows_inserted": <n>,
  "rows_deleted": <n>,
  "columns_dropped": <n>,
  "path": "<path>"
}
```

`path` is the file written: the source, or `output_path` when given.

## Example calls

### Set a cell, insert a row, delete a row

```json
{
  "name": "edit_table",
  "arguments": {
    "path": "/data/app.sqlite",
    "table": "people",
    "set": [{ "row": 0, "col": "name", "value": "ALICE" }],
    "insert_rows": [{ "values": [4, "dave"] }],
    "delete_rows": [2]
  }
}
```

Response:

```json
{ "columns_added": 0, "cells_set": 1, "rows_inserted": 1, "rows_deleted": 1, "columns_dropped": 0, "path": "/data/app.sqlite" }
```

### Drop two columns

```json
{
  "name": "edit_table",
  "arguments": {
    "path": "/data/people.parquet",
    "drop_column": ["notes", 0]
  }
}
```

## Database diff-based save

For SQLite and DuckDB sources, `edit_table` preserves the **diff-based**
save semantics used everywhere in Octa: the reader snapshots each row's
identity on load, and only the rows that actually changed are written
back. In the example above, editing a cell in row 0 issues a single
`UPDATE`, the untouched row stays untouched, the deleted row issues a
`DELETE`, and the inserted row issues an `INSERT`.

Adding a column with `add_column` or removing one with `drop_column` is a
schema change. When that setting is off, Octa reconciles the database
table to the new column set and the diff-save then refills the values,
preserving every row's identity (indexes, constraints, and triggers are not
preserved). When it is on, the column change is refused before
anything is written.

## Errors

| Situation                     | Message                                                        |
|-------------------------------|----------------------------------------------------------------|
| Row/column index out of range | `set: row N is out of range (table has M row(s))`              |
| Unknown column name in `set`  | `set: no column named "..."`                                   |
| Insert row arity mismatch     | `insert_rows: row has N cell(s) but the table has M column(s)` |
| Output format is read-only    | `format ... does not support writing - cannot edit ...`        |

**Past the row cap.** A file read only in part is refused rather than written back
with fewer rows, and stays as it was. Pass `unlimited: true` to read every row. See
[Limits & Truncation](../limits-and-truncation.md#streaming-format-caveat).

## See also

- [`write_table`](write_table.md) writes a new file from inline rows.
- [`read_table`](read_table.md) to inspect the file before/after editing.
- In the app: [Editing](../../usage/editing.md)
