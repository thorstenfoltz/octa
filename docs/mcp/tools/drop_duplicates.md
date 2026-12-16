# `drop_duplicates`

Remove duplicate rows from a table. The named columns form the duplicate
key; with no columns named, whole-row equality is used. Choose whether the
first or last occurrence of each key survives, or merge each group into one
row column by column.

## When to use

- De-duplicating a file before a load or export.
- Collapsing rows that repeat a key (keep the newest/oldest per key).
- Merging records that each know part of the story: one row has the phone
  number, another the address (`merge: true`).

## Input schema

| Parameter     | Type     | Required? | Default        | Description                                                      |
|---------------|----------|-----------|----------------|------------------------------------------------------------------|
| `path`        | string   | no\*      | (no default)   | Path to the file (omit when `open_tab` is set)                   |
| `open_tab`    | string   | no        | (no default)   | Operate on an open GUI tab (`@active` or tab name)               |
| `table`       | string   | no        | (no default)   | Specific table for multi-table sources                           |
| `on`          | string[] | no        | all columns    | Key columns; omit or pass `[]` for whole-row equality            |
| `keep`        | string   | no        | `first`        | `first` or `last`; not with `merge`                              |
| `merge`       | bool     | no        | `false`        | Merge each group into one row instead of dropping repeats        |
| `merge_rules` | object   | no        | (no default)   | Column name to rule, only with `merge` (see below)               |
| `newest_by`   | string   | no        | (no default)   | Date or number column the `newest` rule reads, only with `merge` |
| `limit`       | integer  | no        | server default | Max rows to return. `0` = unlimited                              |
| `unlimited`   | bool     | no        | `false`        | Lift the 2,000,000-row file-loader cap so every row is read      |

\* `path` or `open_tab` is required.

In a number column a number counts by its value, so `1`, `1.0` and `1.00`
are the same key; in a text column the text has to match.

## Merging

With `merge: true` each group becomes one row. Every column takes its first
filled value (empty cells are skipped) unless `merge_rules` names it:
`first`, `last`, `newest` (needs `newest_by`), `common` (most often seen),
`largest` and `smallest` (numbers, dates, times, durations), `sum` (numbers,
exact), `longest` (most characters) or `all` (every different value joined
with a comma and a space; a number or date column becomes text). A rule that
does not fit its column is an error naming the column. Rows whose key cells
are all empty are never merged. The rules are described in full under
[Merging duplicates](../../usage/editing.md#merging-duplicates).

## Response shape

Returns the deduplicated table:

```json
{
  "schema": [ … ],
  "rows": [ [ … ], … ],
  "row_count": 95,
  "truncated": false,
  "total_rows_available": 95,
  "cell_truncated": false
}
```

## Example call

```json
{
  "name": "drop_duplicates",
  "arguments": {
    "path": "/data/contacts.csv",
    "on": ["email"],
    "keep": "last"
  }
}
```

Merging instead, summing the amounts and taking the city from the latest row:

```json
{
  "name": "drop_duplicates",
  "arguments": {
    "path": "/data/orders.csv",
    "on": ["customer"],
    "merge": true,
    "merge_rules": { "amount": "sum", "city": "newest" },
    "newest_by": "seen"
  }
}
```

## See also

- [`find_duplicates`](find_duplicates.md): report the duplicate rows
  instead of removing them.
- In the app: [Editing](../../usage/editing.md#find-duplicates)
- Command line: [`--dedupe`](../../cli/dedupe.md)
