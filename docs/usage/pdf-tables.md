# Tables from PDFs

Invoices, bank statements and reports often arrive as PDFs. Open one in
Octa like any other file and it finds the tables inside.

## Opening

**File -> Open**, the folder sidebar, or `octa invoice.pdf`. When the
PDF holds one table it opens straight away. With several, the table
picker lists them as `Page 1, table 1`, `Page 2, table 1` and so on,
with their columns and row counts; pick one and it opens as a normal
tab. From there it is an ordinary table: filter it, fix it, save it as
xlsx or csv.

A ZUGFeRD or Factur-X invoice carries its data as an attachment, and the
picker lists that first, as **Invoice** and **Invoice lines**: exact
amounts and dates instead of text read off the page. See
[E-invoices](e-invoices.md).

The first row of a table becomes the column names. Numbers and dates are
recognised the same way as in a CSV.

## What counts as a table

A PDF has no tables inside, only pieces of text placed on the page.
Octa groups the text into lines, splits each line where there is a wide
gap, and treats a run of lines that line up into **two or more
columns** as a table. Titles, headings and paragraphs above or between
tables are left out.

That covers most machine-made PDFs. It gets it wrong when:

- a header cell spans two columns: those two columns merge into one;
- a cell wraps onto a second line: the table ends there;
- the columns are close together with no visible gap between them.

## Scanned pages

A scanned page is a **picture** of a page: no text, only pixels. Octa
reads it with [text recognition](text-recognition.md), on your computer,
once its models are downloaded (Octa asks the first time).

- Tables on recognised pages join the others in the picker, and a note
  above the table names the pages that came from pictures. Check their
  figures: recognition can confuse 0 and O, or 1 and l.
- Pages whose picture Octa cannot decode (JBIG2, JPEG 2000) are named in
  the note with the kind of picture.
- Without the models (you chose **Not now**), the tables from the other
  pages open as usual and the note names the scanned pages that were not
  read. A PDF made only of scans says how to get the models.

## Other messages

- **No table found**: the PDF has text, but none of it lines up into
  columns. A letter or a report written in paragraphs gives this.
- **Password-protected**: Octa cannot open protected PDFs. Save an
  unprotected copy first. PDFs that are only protected against editing
  or printing open normally.

## Command line and MCP

Every command that reads a file reads PDFs too, and reads the first
table. `--head`, `--schema`, `--describe` and the other commands that
look at one file take `--table` to read another by its name:

```bash
octa --convert invoice.pdf invoice.csv
octa --describe invoice.pdf --table "Page 1, table 2"
```

To save a later table, open the PDF in the GUI, pick it in the table
picker and use **File -> Save as**.

The MCP tools (`read_table`, `list_tables` and the rest) work the same
way.
