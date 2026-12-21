# Pivot / Unpivot

Reshape a table between **long** and **wide** form, the way a
spreadsheet pivot table does. Open it via
**Analyse -> Pivot / Unpivot...**.

The result always opens in a **new detached tab**, so your original
table is never modified. It runs on the table as you currently see it,
including any unsaved edits.

![Pivot dialog](../assets/screenshots/pivot-dialog.png){ .screenshot-placeholder }

## Pivot (long to wide)

Pivot spreads one column's distinct values into new columns:

| Field             | Meaning                                                                              |
|-------------------|--------------------------------------------------------------------------------------|
| **Spread column** | The column whose values become the new column headers (e.g. `month`).                |
| **Aggregate**     | How to combine values landing in each new cell: `sum`, `count`, `avg`, `min`, `max`. |
| **of**            | The value column being aggregated (e.g. `sales`).                                    |
| **Group by**      | The identity columns kept as rows (e.g. `region`). Empty = every remaining column.   |

**Example.** Spread `month`, aggregate `sum` of `sales`, group by
`region` turns a long sales log into a region-by-month grid of totals.

The rows come out sorted by the group-by columns, so the same pivot gives
the same order every time.

## Unpivot (wide to long)

Unpivot is the reverse: it melts several columns into a name/value
pair. Pick the **columns to unpivot** (at least two), then name the
generated **name column** and **value column**.

**Example.** A wide `region, jan, feb, mar` table becomes a long
`region, name, value` table with one row per region-month.

## Live preview

While the dialog is open it shows, underneath the options:

- a one-line **plain-language description** of what the current settings do
  (for example "Spreads the distinct values of `month` into new columns, using
  sum of `sales`, grouped by `region`."), and
- a small **preview table** of the first few result rows.

So you can see the shape of the result before committing. To stay fast on large
tables the preview runs against a **sample** of the first 1,000 source rows and
shows at most 10 result rows; press **Run** to reshape the full table into a new
tab.

## Save as an Excel pivot table

**Save as Excel pivot...** (in Pivot mode) writes the table and a **real Excel
pivot table** over it into one `.xlsx` file, set up the way the dialog shows:
the grouping columns become its row fields, the column whose values spread out
becomes its column field, and the value column with the aggregate becomes its
value field. Whoever opens the file in Excel gets a pivot they can rearrange
themselves, filter, or switch to another aggregate, as if they had built it.

The file has two sheets: **Data** with the rows (your unsaved edits included)
and **Pivot**, which Excel opens on.

Good to know before you send it:

- **The file holds no pivot results.** Excel builds them from the data sheet
  when it opens the file, which is also why it asks whether to save changes when
  you close it. LibreOffice (unless set to refresh pivots on load), file
  previewers and Octa itself show the pivot sheet empty. The data sheet is
  always complete.
- **Every row goes in.** On a tab that holds only part of its file or table
  (a large file, a database tab not fully loaded) the button is greyed, because
  the pivot would summarise only the loaded rows. Load the whole table first.
- Excel finds a pivot field by its column name, ignoring case, so a table with
  two columns called `Region` and `region` is refused, as is one with more rows
  than an Excel sheet holds (1,048,575 below the header), and a grouping column
  that is also the spread or value column. The button is greyed before you
  pick a file and the reason is shown beside it. A save that fails anyway (the
  file is open in Excel, the disk is full) says why in the same place.
- Without grouping columns, every column except the two you picked becomes a
  row field, the same rule the Pivot itself follows.

## How it works

Both modes build a DuckDB
[`PIVOT` / `UNPIVOT`](https://duckdb.org/docs/sql/statements/pivot)
statement and run it against the active table (exposed to DuckDB as
the table `data`, the same as the [SQL panel](sql.md)). Because the
output is a detached tab with no source path, **Save as** prompts for
a new file and the original is safe.

## Which rows are these?

Right-click a figure of the result and choose **Show rows behind this number** to see the rows
it was counted from. See [Rows behind a number](rows-behind-a-number.md).

## On a live database

On a database tab that holds only part of its table, Pivot runs on the
database and Unpivot on the loaded rows; see
[Analyses on live databases](analyses-on-live-databases.md#pivot-and-time-series).

## Command line and MCP

The same job without the GUI:

- MCP: [`pivot`](../mcp/tools/pivot.md); the Excel pivot is
  [`write_workbook`](../mcp/tools/write_workbook.md) with `pivot`
- CLI: `octa --to-workbook OUT.xlsx FILE --pivot-on COL --pivot-value COL`
  writes the Excel pivot, see the [man page](../cli/man-page.md)

## See also

- [SQL Panel](sql.md) for arbitrary queries, including hand-written
  `PIVOT` statements with multiple aggregates.
- [Summary](summary.md) for per-column statistics.
