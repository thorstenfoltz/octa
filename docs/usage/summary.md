# Summary

The Summary tab answers "what does this table look like?" in one click.
It is the GUI counterpart of the CLI's `octa --describe` and of pandas'
`df.describe()`: one row of statistics per column of the active table.

![Summary](../assets/screenshots/summary-overview.png)

## Opening it

**Analyse -> Summary...** opens a new tab named `Summary - <file>` for
the active table. Unsaved cell edits are included: the statistics
describe the table as you currently see it, not the file on disk.

## What it shows

One row per source column. The column headers are short, lower-case
identifiers (with underscores, no spaces) so the table is easy to reuse
elsewhere; hovering a header explains what the statistic means in your
chosen language. The available statistics are:

| Header                          | Meaning                                              |
|---------------------------------|------------------------------------------------------|
| `column_name`                   | The source column this row describes (always shown). |
| `type`                          | The data type Octa inferred for it (always shown).   |
| `min` / `max`                   | Smallest and largest value.                          |
| `sum`                           | Total of the numeric values.                         |
| `mean` / `median`               | Average and middle value.                            |
| `std_dev`                       | Standard deviation (numeric columns).                |
| `range`                         | Largest minus smallest value.                        |
| `iqr`                           | Interquartile range (q75 minus q25).                 |
| `q25` / `q75`                   | Lower and upper quartiles.                           |
| `mode` / `mode_count`           | Most frequent value and how often it occurs.         |
| `not_null` / `null_count`       | Counts of present and missing values.                |
| `null_percent`                  | Share of missing values in the column.               |
| `unique_count`                  | Exact count of distinct values (nulls excluded).     |
| `distinct_ratio`                | Unique values divided by total rows.                 |
| `text_len_min` / `text_len_max` | Shortest and longest text length in characters.      |
| `total_rows`                    | Row count of the whole table.                        |

## Median and quartiles

The median and the quartiles are exact, worked out from every value. A quartile
between two values is the point between them, as in Excel's `QUARTILE.INC`,
pandas and a database's `PERCENTILE_CONT`: for 1, 2, 3 and 4, `q25` is 1.75 and
the median 2.5. For a column of dates it is the day the quartile falls on, for
a time or a duration a value the column holds.

## How Min / Max work for text

For numbers, dates, and times, **Min** and **Max** are the smallest and
largest values, as you'd expect. For **text** columns the comparison is
*lexicographic* (dictionary order by character code), not by length or
meaning:

- It compares character by character, left to right.
- It is **case-sensitive**, and uppercase letters come before lowercase
  ones, so `"Zebra"` sorts before `"apple"`.
- Digits compare by their character, not their numeric value, so as text
  `"10"` sorts before `"9"` (the character `1` comes before `9`). Numbers
  stored as text do **not** sort numerically.

This matches DuckDB's default string ordering (a plain byte / code-point
comparison with no locale collation), since the figures come from
DuckDB's `SUMMARIZE`. If a column should sort numerically or by date,
give it a numeric or date type (Octa's
[date inference](../getting-started/first-steps.md) and the
[SQL view's](sql.md) `CAST` can help) rather than leaving it as text.

## Choosing which statistics show

**Settings -> Summary** has a checkbox per statistic. Turn off the ones
you don't need and the Summary tab drops those columns; `column_name` and
`type` are always present. The core figures come from a single DuckDB
`SUMMARIZE` pass, plus derived null counts and an exact distinct-value
count (`COUNT(DISTINCT ...)`, so `unique_count` never exceeds the row
count). Switching on `sum` or the text-length statistics adds one extra
aggregate pass, and the `mode` statistics and the median and quartiles add
one small pass per column, so a minimal Summary stays a single query.

## Number formatting

Numeric statistics are stored as real numbers, not text, so they follow
the same display settings as the main table and right-align like numbers.
When **thousand separators** are switched on (**Settings -> Table View**),
figures like `sum`, `total_rows`, and the counts are grouped
(`1,234,567`), and the chosen English / European style sets the grouping
and decimal marks. A numeric column's `min` / `max` / `mode` group too; a
text column's stay verbatim, as do the column name and type. Because the
values stay numeric underneath, saving or exporting the Summary keeps
clean numbers (no separators baked in).

## Working with the result

The Summary tab is an ordinary table tab: you can sort it, filter it,
copy cells, and export it via **File -> Save as**. It is a detached
snapshot with no source path, so it can never overwrite the original
file. Re-run **Analyse -> Summary...** after further edits to get a
fresh snapshot.

For a deeper look at a single column, use
[Value Frequency](value-frequency.md) instead.

## Which rows are these?

Right-click a figure and choose **Show rows behind this number** to see the rows
it was counted from. See [Rows behind a number](rows-behind-a-number.md).

## Command line and MCP

The same job without the GUI:

- Command line: [`octa --describe`](../cli/describe.md)
- MCP: [`profile`](../mcp/tools/profile.md)
