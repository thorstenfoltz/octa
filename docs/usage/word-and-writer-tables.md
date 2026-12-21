# Tables in Word and Writer files

Price lists, schedules and reports often arrive as Word or Writer
documents with the numbers in a table. Open one in Octa and every table
in it becomes a table you can filter, fix and save as xlsx or csv.

## Opening

**File -> Open**, the folder sidebar, or `octa report.docx`. Word files
(`.docx`, `.docm`) and Writer files (`.odt`) open this way.

Every table of the document opens in its own tab, the way every sheet
of an Excel workbook does. Up to five open straight away; a document
with more shows a list where you tick the tables you want. The number
is **Word and Writer tables to auto-open** in
**Settings -> Opening files**.

## Names

A table is named after its caption, the line Word's **Insert Caption**
or Writer's **Insert -> Caption** puts above or below it (`Table 1:
Prices`). A caption above the table wins; one below counts when there
is none above. A table without a caption is `Table 2`, by its place in
the document. Two tables with the same caption become `Prices` and
`Prices (2)`.

## Column names

Rows marked as header rows name the columns: **Repeat as header row at
the top of each page** in Word, **Heading** rows in Writer. With two or
more header rows, each column's name joins its header cells, so a
`Sales` cell spanning `Q1` and `Q2` gives the columns `Sales Q1` and
`Sales Q2`. A table with no header rows takes the first row. An empty
name becomes `Column 3`, a repeated one gets `(2)`.

## What is read

- **Merged cells** repeat their value in every cell they cover, so each
  row stands on its own.
- **Several paragraphs in one cell** become one value with line breaks;
  tabs and line breaks inside a paragraph stay.
- **Tracked changes** read as if accepted: inserted text is there,
  deleted text and deleted rows are not.
- **Comments, footnotes and endnotes** are left out.
- **A table inside a table** is listed as a table of its own. A table
  that only holds other tables (a layout table) is left out.
- **Numbers and dates** are recognised the same way as in a CSV.

## Not supported

- Old binary Word files (`.doc`). Save them as `.docx` first.
- Password-protected files. Octa says the file is protected; save an
  unprotected copy first.
- A document with no tables says so instead of opening empty.

## Command line and MCP

Every command that reads a file reads Word and Writer files too, and
reads the first table. `--head`, `--schema`, `--describe` and the
other commands that look at one file take `--table` to read another by
its name:

```bash
octa --convert report.docx report.csv
octa --describe report.odt --table "Table 2"
```

To save a later table as a file, open the document in the GUI and use
**File -> Save as** on its tab. Over MCP, `list_tables` lists the tables
and `read_table` with `table` reads one.

## See also

- [Tables from PDFs](pdf-tables.md)
- [Supported formats: HTML](../getting-started/supported-formats.md#html),
  where every table of a web page opens the same way.
