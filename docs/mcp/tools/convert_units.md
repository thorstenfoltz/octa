# `convert_units`

A column of measurements in another unit, as a new column right after it.
The same engine as the GUI's [Convert units](../../usage/convert-units.md)
and `octa --convert-units`. Changes no file.

Read-only, so it stays available under `--mcp-read-only`.

## Input schema

| Name          | Type   | Meaning                                                              |
|---------------|--------|----------------------------------------------------------------------|
| `path`        | string | The file. May be a cloud URL.                                        |
| `open_tab`    | string | Use an open GUI tab instead (name, or `@active`).                    |
| `table`       | string | Sheet or table name for multi-table sources.                         |
| `column`      | string | The column holding the values.                                       |
| `to`          | string | The unit to convert into, by symbol or name (`lb`, `pounds`).        |
| `from`        | string | The unit every value is in. Leave out when the cells name their own. |
| `unit_column` | string | A column naming the unit of each row. Not together with `from`.      |
| `limit`       | number | At most this many rows in the answer; `0` for all.                   |

Without `from` and `unit_column`, each cell names its own unit (`12 kg`). A
cell naming its own unit keeps it in every case. The units are listed under
[Which units](../../usage/convert-units.md#which-units).

## Response shape

For a `weight` column holding `12 kg`, `500g` and `heavy`, with `to: "lb"`:

```json
{
  "column": "weight_lb",
  "converted": 2,
  "unreadable": 1,
  "other_quantity": 0,
  "table": {
    "schema": [
      { "name": "weight", "type": "Utf8" },
      { "name": "weight_lb", "type": "Float64" }
    ],
    "rows": [["12 kg", 26.4554714622], ["500g", 1.10231131092], ["heavy", null]],
    "row_count": 3,
    "truncated": false,
    "total_rows_available": 3
  }
}
```

Only the source column and the new one come back. `unreadable` counts values
without a readable number or unit, `other_quantity` values in a unit of
another kind (`3 km` converted into pounds); both are null in the new column.

## See also

- Command line: [`--convert-units`](../../cli/convert-units.md)
- In the app: [Convert units](../../usage/convert-units.md)
