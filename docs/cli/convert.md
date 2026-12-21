# `octa --convert`

Convert a file from one format to another, going through Octa's
shared `FormatRegistry`, the same reader and writer the GUI uses.
Format inference is **extension-driven**: `.csv` reads as CSV,
`.parquet` writes as Parquet, etc.

## Synopsis

```bash
octa --convert IN OUT [--sort-by COLS [--sort-desc COLS] [--natural]] [--password-env VAR]
```

Both `IN` and `OUT` are file paths. Octa picks readers/writers based
on the extensions. The `-f / --format` flag has **no effect** here:
`--convert`'s output format is locked to the output extension.

## Sorting

`--sort-by COLS` sorts the rows before they are written, first key
first (comma-separated or repeated). `--sort-desc COLS` names the
`--sort-by` columns that sort high to low, and `--natural` sorts text
naturally (`file2` before `file10`) instead of letter by letter. The
default is letter order, whatever the app's text-order setting says.
A column the file does not have is refused with a message naming it.

`--convert` reads the whole file however long it is, so no row is lost and a
sort covers all of them. `--rows N` limits that on purpose: a warning on stderr
then says how many rows were read, and a limited read is refused if the output
is the input file, since it would cut that file short.

```bash
octa --convert sales.csv sorted.parquet --sort-by region,amount --sort-desc amount
```

## Password-protected output

`--password-env VAR` writes each output inside its own AES-256 zip and takes
the passphrase from the environment variable `VAR`. It is never read from the
command line, which would leave it in shell history and process lists. Only a
zip is written: `out.csv` becomes `out.csv.zip`, with no plain copy beside it.
A missing or empty variable is an error that names the variable, never its
value.

```bash
OCTA_PW='correct horse' octa --convert data.csv out.csv --password-env OCTA_PW
```

Octa opens these zips on any system; other tools need 7-Zip (Windows) or
Keka (Mac). See [Password-protected files](../usage/protected-files.md).

## Examples

```bash
# CSV → Parquet
octa --convert sales.csv sales.parquet

# Excel → SQLite
octa --convert workbook.xlsx tidy.sqlite

# JSON → Arrow IPC
octa --convert data.json data.arrow

# Stata → CSV
octa --convert survey.dta survey.csv

# JSON Lines → DuckDB
octa --convert events.jsonl events.duckdb
```

On success, Octa writes a summary to stderr:

```text
wrote 14523 rows × 7 columns to sales.parquet
```

(stderr so it doesn't contaminate the data going to stdout, even
though `--convert` writes to a file rather than stdout.)

## Read-only target rejection

A handful of formats are read-only: Octa knows how to parse them
but can't write them back:

- SAS (`.sas7bdat`)
- Microsoft Access (`.mdb`, `.accdb`)
- QlikView data (`.qvd`)
- R datasets (`.rds`, `.rdata`, `.rda`)
- HDF5 (`.h5`, `.hdf5`, `.hdf`)
- MATLAB (`.mat`)
- NetCDF v3 (`.nc`)
- EPUB (`.epub`)
- GeoJSON (`.geojson`)

If you try to use one as the **output** of `--convert`, Octa rejects
the request with a clear error before touching the file:

```bash
$ octa --convert data.parquet data.sas7bdat
error: format SAS does not support writing; pick a different output extension
```

These formats work fine as **input**: `octa --convert input.sas7bdat
output.csv` is perfectly valid.

## What conversions are safe

The general rule: anything Octa reads to the same `DataTable`
representation, Octa writes consistently. Some round-trips lose
fidelity at the format boundary:

| Conversion                 | Notes                                                                                                                                                             |
|----------------------------|-------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| Parquet ↔ Arrow IPC        | Lossless. Same Arrow type system underneath.                                                                                                                      |
| CSV → Parquet              | Type inference applies on read (numeric detection, date inference). The Parquet output is properly typed.                                                         |
| Parquet → CSV              | Round-trip safe for plain types; `Decimal` columns serialise to text.                                                                                             |
| Anything → SQLite / DuckDB | Schema preserved; one table named after the file's stem.                                                                                                          |
| SQLite / DuckDB → Anything | The selected table's data is exported.                                                                                                                            |
| Anything → Excel           | Single worksheet, no formatting. Excel's per-cell character limit (32,767) is enforced by `rust_xlsxwriter`; cells longer than that fail the write with an error. |
| Anything → JSON            | Pretty-printed array of objects. Binary cells become hex strings.                                                                                                 |

## When to use it

- **One-shot reformat**, preferred over opening in the GUI and
  Save-As when you don't need to inspect the data.
- **Pipelines**: `octa --convert in.csv stage1.parquet` is part of
  CI / batch jobs.
- **Type coercion**: round-trip CSV → Parquet → CSV to apply
  Octa's type inference and normalise the date columns.

For non-trivial transformations, `--sql` followed by `--convert` is
the usual pattern (run a SQL query, save the result):

```bash
# Filter rows then convert
octa --sql in.csv -q 'SELECT * FROM data WHERE region = "EU"' -f csv > eu.csv
octa --convert eu.csv eu.parquet
```

## Notes

- **Stdin / stdout aren't supported.** Both paths must be real files.
  Octa needs the extension to pick the format.
- **CSV delimiter is preserved on input** (Octa detects the
  delimiter on open), and is `,` by default on output.
- **Multi-table sources** (SQLite, DuckDB with > 1 table) export
  the **first** table only. To export a specific table, open the
  file in the GUI, pick the table, and use **File → Save as**.
- **Memory**: `--convert` loads the input table fully into memory
  before writing. For files larger than RAM, slice with
  `octa --sql ... LIMIT N` first.

## Write options

Two Parquet knobs are available on the command line:

```bash
octa --convert data.csv data.parquet --compression zstd
octa --convert data.csv data.parquet --row-group-size 100000
```

- `--compression CODEC`: one of `uncompressed`, `snappy`, `zstd`,
  `gzip`, `lz4`. An unknown name is rejected at parse time, naming the
  valid set, rather than silently falling back mid-write.
- `--row-group-size N`: rows per row group. Larger groups scan faster;
  smaller groups let readers skip more precisely.

Both are ignored by non-Parquet targets. Without them the values come
from **Settings > Saving files > Write options**, so the command line and the
app write the same files; with no saved settings the built-in defaults
apply (`zstd`, writer-default row groups). The same flags work on
[`--batch-convert`](batch-convert.md), and the GUI equivalents live under
Settings and in the Batch convert dialog.

### Character set

A CSV, TSV, text or fixed-width target is written in UTF-8 unless you
name another character set:

```bash
octa --convert data.parquet export.csv --encoding windows-1252
octa --convert data.parquet export.csv --encoding windows-1252 --replace-unstorable
```

- `--encoding NAME`: `utf-8` (the default), `utf-8-bom` (UTF-8 for
  Excel, with the byte order mark), `utf-16le`, `utf-16be` (big-endian),
  `windows-1252`, `iso-8859-15`, `windows-1250`, `windows-1251`,
  `windows-1253`, `windows-1254`, `windows-1257`, `shift_jis`,
  `gb18030`, `big5`, `euc-kr`, or any other WHATWG label. An unknown name fails the write.
  Any other target (JSON, Excel, Parquet, ...) has no character set to
  pick, so naming one for it is refused.
- `--replace-unstorable`: a character the set cannot store is written as
  the closest plain letter (o for ő, a straight quote for a curly one,
  `EUR` for the euro sign where it does not fit, `?` for the rest).

Without `--replace-unstorable`, a value the set cannot store stops the
write before the target is touched: Octa exits 1 and lists up to 50 of
those characters with their row and column, plus the total count. Without
`--encoding` the character set saved in Settings applies. Tables printed
to standard output by other actions stay UTF-8.

### Time zones

Parquet, Arrow, DuckDB and Lance targets keep the time zone of a date and
time column. Every other target has no place for it, and `--time-zones`
says what to do:

```bash
octa --convert trips.parquet trips.xlsx --time-zones text
octa --convert trips.parquet trips.csv --time-zones column
```

- `lose`: write the date and time alone.
- `text`: write text with the zone in it, `2020-07-01 07:35:48 UTC`.
- `column`: write the date and time and add a text column with the zone after
  the last one. It is named after the date column, `pickup_zone`; the ending
  comes from Settings.

A CSV whose times carry an offset (`2020-07-01T09:35:48+02:00`) counts as such a
column when every value has the same one. Where the offsets differ, or some
values have none, the column is
[written as text](../usage/saving.md#offsets).

Without the flag the answer saved in
[Settings](../usage/saving.md#time-zones) applies. While that is to ask, the
date and time is written alone and a note on standard error names the columns:

```text
note: trips.csv does not hold the time zone of pickup; --time-zones text or column keeps it
```

### Values that do not fit

Every column of a Parquet, Arrow or ORC file has one type. A value of another
kind, such as text that SQLite lets stand in a column of numbers, is empty in
the file. The file is still written, and a warning on standard error names each
column, how many values it was, and the first of them:

```text
warning: shop.parquet: 12 value(s) in column price do not fit its type Int64 and are empty in the file, the first is n/a
```

Every action that writes such a file says this, not only `--convert`. To keep
the values, write a format without column types, such as CSV, or turn the column
into text first.

### Fixed width

A `.fwf` or `.prn` target is written as fixed-width text: every value
padded to its column's width, one row per line. Without flags each column
is as wide as its longest value or name, with one space between columns
and the column names on the first line, so Octa reads the file back as it
was. A layout sheet from a bank or a payroll office usually gives exact
widths and no gaps:

```bash
octa --convert staff.csv staff.fwf
octa --convert staff.csv payroll.prn --fwf-widths 6,30,10 --fwf-no-header --fwf-no-gap
```

- `--fwf-widths LIST`: the width of every column in characters, one per
  column in order. Numbers sit at the right edge of their column,
  everything else at the left. A list of the wrong length stops the
  write and names both counts.
- `--fwf-no-header`: leave out the line of column names.
- `--fwf-no-gap`: no space between columns. Without the gap Octa cannot
  find the columns again when it reads the file back.
- `--fwf-cut`: cut a value longer than its column to fit instead of
  stopping.

A value longer than its column stops the write before the target is
touched: Octa exits 1 and lists up to 50 of them with their row and
column, plus the total count. `--encoding` sets the character set here as
for a CSV; widths count characters, not bytes. Zero filling is in the
app's Save as window only.

## See also

- [Supported formats](../getting-started/supported-formats.md) for
  the full read/write matrix.
- [`octa --sql`](sql.md) for filtering before conversion.
- [MCP `convert` tool](../mcp/tools/convert.md) is the same
  conversion surface via MCP.
- In the app: [Saving](../usage/saving.md)
- MCP: [`write_table`](../mcp/tools/write_table.md)
