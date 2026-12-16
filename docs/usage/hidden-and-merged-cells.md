# Hidden rows and merged cells in Excel

A workbook someone sends you often hides things: helper rows, a column of
working figures, a whole sheet of lookups. It also merges cells, so one
region name stands for the three rows below it. Octa opens the sheet the
way the sender saw it in Excel.

## What you see

- **Hidden rows** stay hidden. Click **Hidden rows N** in the status bar,
  or use **Edit > Show hidden rows**, to bring them back.
- **Hidden columns** stay hidden. **Columns > Show hidden columns** brings
  them back. When Excel hides every column
  of a sheet, Octa shows them all and the banner says how many Excel hides.
- **Merged cells** that cover more than one row repeat their value in
  every cell they cover, so a region merged over three rows reads as that
  region in each row. Sorting, filtering and grouping then see it on every
  row, as they should. A merge on a single row, however wide (a title, a
  subtitle or a section band), is left alone, because it belongs to no
  row's data. A merge in the header row is left alone too, so no column is
  renamed after its neighbour.
- **Hidden sheets** open as tabs like the others. Hover the tab: it says
  **Hidden in Excel**, or **Very hidden in Excel** for a sheet that only a
  macro can show there.

A banner above the table says what Excel hides:

> Excel hides 2 rows and 1 column of this sheet. The workbook has 1 hidden
> sheet. **Dismiss**

It goes away by itself once nothing on the tab is hidden any more and the
workbook hides no sheet, or when you click **Dismiss**.

Hidden rows and columns are hidden from view only. They are still in the
table, and Save writes them.

## Saving

**Save** writes your changes into the workbook and nothing else: Excel's
hidden rows, hidden columns and merged ranges stay exactly as they were.
The values Octa repeated over a merge are part of what it read, so they are
never written back. A value you type into a cell inside a merge is written
to that cell, which Excel does not show while the merge is there.

**Save as** writes a new file with every row and column visible and no
merges.

## Command line and MCP

The command line and the MCP tools read every row, hidden or not, and repeat
merged values as the app does. What Excel hides stands in a note: on stderr
for the command line,

```text
note: report.xlsx: Excel hides 2 rows and 1 column of this sheet. The workbook has 1 hidden sheet.
```

and in the answer's `layout_note` for the MCP tools.

## What is read

- `.xlsx` and `.xlsm`: hidden rows, hidden columns, merges and hidden
  sheets.
- `.xls` and `.xlsb`: merges and hidden sheets. Hidden rows and columns
  in these files open visible.

Rows hidden by an Excel filter are hidden rows like any other. Grouped rows
that are collapsed are hidden too, and the outline itself is not shown.

## Try it

`samples/features/hidden_and_merged.xlsx` has two hidden rows, a hidden
column, a region merged over three rows, a title merged over the header,
and a hidden and a very hidden sheet.

## See also

- In the app: [Several tables on one sheet](sheet-tables.md),
  [Saving](saving.md#excel-xlsx-xlsm),
  [Supported formats](../getting-started/supported-formats.md)
- On the command line: [`--head`](../cli/head.md),
  [`--describe`](../cli/describe.md)
- Through MCP: [`read_table`](../mcp/tools/read_table.md)
