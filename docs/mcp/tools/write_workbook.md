# `write_workbook`

Write several tables into one `.xlsx`, one worksheet per entry.

A **write** tool: it is dropped when the server runs with `--mcp-read-only`,
and it refuses to run on a read-only assistant profile.

Use this instead of calling [`convert`](convert.md) once per table when the
user wants a single file. Five separate spreadsheets is not how anyone sends a
workbook to a colleague.

## Input schema

| Name       | Type     | Meaning                                    |
|------------|----------|--------------------------------------------|
| `out_path` | string   | Destination `.xlsx` path.                  |
| `sheets`   | object[] | One entry per worksheet, in workbook order |
| `pivot`    | object   | Optional native Excel pivot table, below.  |

Each entry in `sheets`:

| Name       | Type   | Meaning                                                 |
|------------|--------|---------------------------------------------------------|
| `path`     | string | Source file for this sheet. May be a cloud URL.         |
| `open_tab` | string | Use an open GUI tab instead (name, `@active`, or `#2`). |
| `table`    | string | Sheet or table name for a multi-table source file.      |
| `name`     | string | Worksheet name. Default: the file stem or the tab name. |

`pivot` adds a real Excel pivot table over the **first** sheet, on a sheet of
its own after the data:

| Name    | Type     | Meaning                                                    |
|---------|----------|------------------------------------------------------------|
| `on`    | string   | Column whose values become the pivot's columns.            |
| `value` | string   | Column the pivot aggregates.                               |
| `agg`   | string   | `sum` (default), `count`, `avg`, `min` or `max`.           |
| `group` | string[] | Row fields. Default: every column except `on` and `value`. |

Excel builds the pivot's numbers when it opens the file, so other programs may
show it empty until it is refreshed. To get the numbers themselves, use
[`pivot`](pivot.md). See [Pivot](../../usage/pivot.md#save-as-an-excel-pivot-table).

## Example call

```json
{
  "out_path": "quarter.xlsx",
  "sheets": [
    { "path": "sales.csv", "name": "Sales" },
    { "path": "returns.parquet", "name": "Returns" },
    { "path": "stock.json" }
  ]
}
```

## Response shape

```json
{
  "path": "/home/you/quarter.xlsx",
  "sheets": ["Sales", "Returns", "stock"],
  "rows": [1200, 87, 340]
}
```

`sheets` is what the workbook actually contains, which may differ from what was
asked for: sheet names are corrected to Excel's rules before writing, at most 31
characters, no forbidden punctuation, and duplicates numbered `Report`,
`Report_2`. A write therefore cannot produce a workbook Excel refuses to open.
With a `pivot`, its sheet (`Pivot`) is the last name in `sheets`; `rows` lists
the data sheets only.

## Notes

- **Every source is read before anything is written.** A workbook half-written
  because the fifth source was unreadable is worse than no workbook at all.
- Multi-table sources contribute their named `table`, or their first table if
  `table` is omitted.
- The GUI equivalent is **File > Export workbook...** and the CLI equivalent is
  `octa --to-workbook OUT.xlsx FILE...`; see [Saving](../../usage/saving.md).
  The pivot is the Pivot dialog's **Save as Excel pivot...** and the CLI's
  `--pivot-on`.
- A pivot is refused, before anything is written, when its columns are not in
  the first sheet, when it has no rows or more than an Excel sheet holds, or
  when two column names differ only in case (Excel finds a pivot field by its
  name, ignoring case).
