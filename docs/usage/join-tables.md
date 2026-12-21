# Join Tables

**Data > Join tables...** (Ctrl+Shift+Q) matches rows between two open
tabs, like a spreadsheet VLOOKUP or a SQL JOIN. You need a second table open
in another tab first; otherwise Octa shows a reminder in the status bar.

## How it works

Pick the **left** table and the **right** table, then add one or more
**conditions**. Each condition pairs any column of the left table with any
column of the right table through an operator:

`=` equal, `<` less than, `<=` less or equal, `>` greater than, `>=` greater
or equal.

The columns do **not** need the same name, and their **types do not need to
match** - Octa converts both sides to a common type before comparing (numbers
when both are numeric, otherwise text). So you can join a numeric `id`
against a text `ref`, or keep rows where one table's date is `>=` another's.
Dates and times in two time zones match by the moment, see
[Two time zones](#two-time-zones).
Add several conditions to require all of them (an AND join).

Then pick the join type (hover a type in the list for what it keeps):

- **Inner** - keep only rows that match.
- **Left** - keep every row of the left table, filling unmatched right
  columns with empty cells.
- **Right** - keep every row of the right table.
- **Full** - keep every row of both.
- **Semi** - keep the left rows that have a partner, with the left
  table's columns only. A left row with three partners still appears
  once. "Which customers have ordered?"
- **Anti** - keep the left rows that have **no** partner, left columns
  only. "Which customers have never ordered?"
- **As-of** - give every left row the **nearest** right row instead of
  an equal one. See below.

The matched result opens in a new tab. Joins run through DuckDB, so they are
fast even on large tables. A column name both tables carry, the key
included, appears once per table: the right table's copy is numbered
(`id`, `id_2`).

## As-of join: the nearest row, not an equal one

A trade at 09:03:30 has no quote at exactly that second. What you want
is the last quote **before** it. That is an as-of join:

- Add the `=` conditions that must match exactly, for example
  `ticker = ticker`.
- Add **exactly one** `>=` or `<=` condition for the column to search
  along, usually a time or a date: `time >= time` takes the nearest
  **earlier** right row, `time <= time` the nearest **later** one.
- Pick **As-of**.

Every left row stays. One with no earlier row (a trade before the first
quote, a ticker without quotes) keeps empty right columns. Dates and
datetimes are compared as dates, never as text. With no inequality, or
more than one, the dialog says so instead of guessing.

`samples/features/trades.csv` and `quotes.csv` in the repository are
built for trying it.

## Two time zones

On a summer day 09:00 in Berlin and 07:00 in UTC are the same moment, so the
two match, and the key columns of the result are in UTC.

To match the clocks you see in the tables instead, switch off **Settings > SQL
> Time zones > Joins compare dates by the moment**. Then 09:00 matches only
09:00, whatever zones the columns are in, and each column keeps its own time
zone. The setting holds for this dialog, the [join diagnostics](join-diagnostics.md),
`octa --join` and the MCP tools `join_tables` and `diagnose_join`. A `JOIN`
written in SQL has [its own setting](sql.md#two-time-zones-in-one-query), which
works the other way round by default.

## Command line and MCP

The command-line `octa --join` (see the [`--join`](../cli/join.md)
reference) and the [`join_tables`](../mcp/tools/join_tables.md) MCP /
assistant tool join on shared **column names** (`--join-on`) and know
every join type above. For an as-of join there, the **last** `--join-on`
column is the one matched to the nearest earlier value, so put the time
last: `--join-on ticker,time --join-type asof`. The in-app dialog is the
place for different column names, other operators, or a nearest later
row. To stack tables vertically instead, use
[Union Tables](union-tables.md).

To join by location instead (the region each point lies in, or the nearest
store), pick **Spatial** as the join type; see [Spatial join](spatial-join.md).
