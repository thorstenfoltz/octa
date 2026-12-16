# E-invoices

An e-invoice is an invoice a program can read: the seller, the buyer, the
dates, every line and every total are stored as data, not only printed on a
page. Octa opens the common European kinds as tables:

- **XRechnung**, Germany's e-invoice for public buyers, in either of its two
  syntaxes (UBL or CII). The file is XML.
- **ZUGFeRD** (version 2) and **Factur-X**, its French twin: a PDF you can
  read like any invoice, with the same data attached inside it as an XML
  file.

Read-only: Octa shows an invoice, it does not change or write one.

## Opening

Open the file as any other: **File -> Open**, the folder sidebar, or
`octa rechnung.xml`. Octa recognises the invoice by what is inside, so a
`.xml` file that is no invoice still opens as XML.

An **XML invoice** opens as two tabs:

| Tab               | What it holds                                                                                                           |
|-------------------|-------------------------------------------------------------------------------------------------------------------------|
| **Invoice**       | One row: number, type, issue, due and delivery date, currency, seller, buyer, references, totals, bank account, notes   |
| **Invoice lines** | One row per line: item, description, item number, quantity, unit, unit price, net amount, VAT category and rate, period |

An invoice that carries no lines (the ZUGFeRD MINIMUM profile) opens the
Invoice tab only.

A **ZUGFeRD or Factur-X PDF** opens the table picker, with **Invoice** and
**Invoice lines** first and any tables printed on its pages after them (see
[Tables from PDFs](pdf-tables.md)). Tick both invoice tables and open them.

## The columns

Both syntaxes give the same columns, so a UBL invoice and a CII invoice can be
stacked with **Union** or compared with **Compare** without renaming
anything. Every line row starts with the invoice number, so the lines of many
invoices can be joined back to their invoice.

- **Amounts** are exact: `583.10` is the number 583.1, never 583.0999.
- **Dates** are dates: CII's `20261005` reads as 2026-10-05, like UBL's
  `2026-10-05`.
- **Codes are given their names**: invoice type `380` reads `Invoice`, `381`
  `Credit note`; unit `HUR` reads `hour`, `C62` `piece`; VAT category `S`
  reads `Standard rate`, `AE` `Reverse charge`. A code Octa has no name for is
  kept as written.
- **Postcodes and line numbers** are text, so `04177` keeps its zero.
- **VAT stated in two currencies**: the total in the invoice's own currency.

## Many invoices at once

Select several invoice files in the folder sidebar and choose **Union...**:
their Invoice tables stack into one table with a row per invoice. On the
command line, `octa --union` does the same.

## What is not read

- **ZUGFeRD 1.0** (2014) uses an older layout. Its XML opens as plain XML,
  its PDF as a PDF.
- Only the **first bank account** of an invoice is shown.
- Allowances and charges on the whole invoice appear as their **totals**
  only, not one by one.
- Octa does not check that an invoice is valid. A validator such as the KoSIT
  one does that.

## Command line and MCP

Every action that reads a file reads an e-invoice. The Invoice table comes
first; name a table with `--table` where the action takes it:

```sh
octa --head rechnung.xml
octa --describe rechnung.pdf --table "Invoice lines"
octa --convert rechnung.xml rechnung.xlsx
```

For AI agents, the MCP tools [`list_tables`](../mcp/tools/list_tables.md) and
[`read_table`](../mcp/tools/read_table.md) (with `table: "Invoice lines"`) do
the same.
