# `transform_columns`

**Rename, cast, or drop columns** of a tabular file and write the result back.
This is the column-level edit that [`edit_table`](edit_table.md) deliberately
does not do (that one only changes cells/rows).

This is a **write** tool, so it is removed under `--mcp-read-only` (alongside
`write_table`, `edit_table`, `convert`, and `anonymize`).

## When to use

- Tidy up a schema before a load: drop junk columns, rename, fix types.
- Re-type a string column to `Int64` / `Float64` / `Date32` / a time or
  duration and convert its cells in one pass.

## Input schema

| Parameter     | Type     | Required? | Default          | Description                                                                                                                                                                                                                                                                                         |
|---------------|----------|-----------|------------------|-----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| `path`        | string   | yes       | (no default)     | Path to the source file                                                                                                                                                                                                                                                                             |
| `open_tab`    | string   | no        | (no default)     | Reserved: an open GUI tab is refused with an error here. Use `path`.                                                                                                                                                                                                                                |
| `drop`        | string[] | no        | `[]`             | Column names to drop (applied first)                                                                                                                                                                                                                                                                |
| `rename`      | object[] | no        | `[]`             | `{ "from": NAME, "to": NAME }` pairs (applied after drops)                                                                                                                                                                                                                                          |
| `cast`        | object[] | no        | `[]`             | `{ "column": NAME, "type": ARROW_TYPE }` (applied last)                                                                                                                                                                                                                                             |
| `output_path` | string   | no        | overwrite `path` | Where to write the result; format follows its extension                                                                                                                                                                                                                                             |
| `unlimited`   | bool     | no        | `false`          | Lift the 2,000,000-row file-loader cap so every row is rewritten                                                                                                                                                                                                                                    |
| `zoneless_as` | string   | no        | `text`           | For `Timestamp` casts: how values without a zone are read when others in the same column have one: `text` (they keep their text), `utc`, or an IANA zone name such as `Europe/Berlin`. Required for a column with zoned and zone-less values: without it the call is refused and nothing is written |
| `keep_zone`   | bool     | no        | `false`          | For casts to a date and time: add `<column>_zone` after a column that mixes zones, holding the zone each value was written in                                                                                                                                                                       |

Operations apply in a fixed order: **drop**, then **rename**, then **cast** (so
cast/rename refer to the post-drop column set, and cast uses the new names).
`type` is an Arrow type name, e.g. `Int64` / `Float64` / `Utf8` / `Boolean` /
`Date32` / `Time64(Microsecond)` / `Duration(Microsecond)`, or the words
`time` and `duration` for the last two (see
[Times and durations](../../usage/times-and-durations.md)). A cast is
refused, and nothing is written, when any value would not convert (`c1` or
`10.1` to `Int64`): Parquet and the other typed formats would write such a
value empty, and without `output_path` that would be the source file. The
error names the column, how many values and the first of them with its row;
empty cells do not count. A cast to a number is refused the same way when a
value would lose a leading zero (`01067`, `0007`), and so is a rename to a
name another column already has. Database files
(SQLite / DuckDB / GeoPackage) are not valid sources or targets.

A cast to text keeps a value as it reads in the table: the whole number `1`
becomes `1`. A CSV or TSV written over itself keeps its separator, decimal
mark, character set and byte order mark. With an `output_path` to another file,
a CSV is written with commas, points and UTF-8.

## Dates and time zones

A cast to `Date32` or a `Timestamp` reads the text the way
[Change column type](../../usage/change-column-type.md) does: one layout per
column, zones counted. A value that does not read refuses the cast, as
above; only the zone-less values that `zoneless_as: "text"` asks for keep
their text. Whatever unit or
zone the requested type names, the column comes out as `Date32` or a
microsecond `Timestamp` whose zone follows the values: none when no value
has one, the zone every value shares (each cell keeps the time as written,
e.g. `Timestamp(Microsecond, Some("+02:00"))`), or UTC when they differ.
Values read with `zoneless_as` count as that zone. The answer gains
`date_casts`, listing per cast column `converted`, `kept_as_text`, `zone`
(the zone the column's type names, when it names one), `zones`
(only when the column mixes zones; values without a zone are counted under
the key `"no zone"`) and `zone_column` (when `keep_zone` added
one).

```json
"date_casts": [
  { "column": "pickup", "converted": 2, "kept_as_text": 1, "zone": "UTC",
    "zones": { "UTC": 1, "+02:00": 1 }, "zone_column": "pickup_zone" }
]
```

## Response shape

```json
{
  "rows_written": 1000,
  "cols_written": 4,
  "columns": [ { "name": "id", "type": "Int64" }, … ],
  "output": "/tmp/cleaned.parquet"
}
```

## Example call

```json
{
  "name": "transform_columns",
  "arguments": {
    "path": "/tmp/raw.csv",
    "output_path": "/tmp/cleaned.parquet",
    "drop": ["notes"],
    "rename": [ { "from": "amt", "to": "amount" } ],
    "cast": [ { "column": "amount", "type": "Float64" } ]
  }
}
```

**Past the row cap.** A file read only in part is refused rather than written back
with fewer rows, and stays as it was. Pass `unlimited: true` to read every row. See
[Limits & Truncation](../limits-and-truncation.md#streaming-format-caveat).

## See also

- [`edit_table`](edit_table.md): change cells / insert / delete rows in place.
- [`anonymize`](anonymize.md): mask / scramble column values.
- In the app: [Rename columns](../../usage/rename-columns.md), [Change column type](../../usage/change-column-type.md)
