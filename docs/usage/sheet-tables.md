# Several tables on one sheet

Reports made in Excel often put more than one table on a sheet: a title at
the top, two tables side by side, a third one further down. Opened as one
table such a sheet is a mess, since the second table's header lands among
the data and the columns of both run together. Octa finds the tables and
offers to open each one on its own.

## Opening them

Open the workbook as usual. When a sheet holds two or more tables, a
banner above it says so:

> This sheet holds 3 tables, side by side or one under another.
> **Open as 3 tables** | **Dismiss**

**Open as 3 tables** opens each table in a tab of its own, named after the
sheet and its number (`Report, table 1`, `Report, table 2`, ...) with its
own header row as the column names. Numbers and dates are typed per table,
and formulas come along as on any sheet. The sheet's own tab closes, unless
you changed something in it. **Dismiss** keeps the sheet as one table.

Nothing changes until you click: a sheet always opens whole first, as it
did before.

## What counts as a table

Octa splits the sheet at rows that are empty from edge to edge, then at
columns that are empty from top to bottom, and again inside each piece
until nothing splits any more. Then it checks each piece:

- a **table** is at least two rows, a header and data, whose first row is
  all text, as a header is;
- a piece whose first row holds a number or a date is data cut off by an
  empty row, and joins the table above it;
- a single row of text, such as a title or a note under a table, is no
  table.

Only a sheet with **two or more** tables gets the banner. One table under a
title is still the ordinary sheet.

It gets it wrong when:

- a table has no header row, or a header holding a number (a year such as
  `2026`): its first row does not look like a header, so the piece joins
  the table above it, or is left out when there is none;
- a table holds only text and has an empty row in the middle: the rows
  below the gap look like a new table with its own header;
- two tables touch, with no empty row or column between them: they read as
  one.

## Command line and MCP

The tables are named the same way everywhere. `--describe` with `--table`
reads one:

```bash
octa --describe report.xlsx --table "Report, table 2"
```

The MCP tool [`list_tables`](../mcp/tools/list_tables.md) lists each sheet,
followed by the tables found on it, with their columns and row counts;
[`read_table`](../mcp/tools/read_table.md) and the other tools take the name
as their `table`. A sheet that is really called `Report, table 2` wins over
the found table of that name.

## Try it

`samples/features/several_tables.xlsx` holds a title, two tables side by
side and a third below them with a formula, and a second sheet with one
ordinary table.

**See also:** [Header row](header-row.md) for a single table that starts
below a title, [Tables from PDFs](pdf-tables.md).
