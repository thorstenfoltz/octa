# Saving

Octa supports writing for most formats it reads. Save semantics vary
by format family; this page covers what to expect for each.

## Quick reference

- **File → Save** (Ctrl+S) writes back to the original path in the
  original format.
- **File → Save as…** lets you pick a new path and / or a different
  format. The output format is chosen from the file extension you
  type in the save dialog. Afterwards it may ask a few things first, see
  [Save as: the questions](#save-as-the-questions).
- **File → Save with password…** writes the table into a password-protected
  zip (AES-256). See
  [Password-protected files](protected-files.md#saving-with-a-password).
- Closing a tab or quitting Octa with unsaved changes pops a
  *"Save? Don't Save? Cancel?"* confirmation.

The status bar shows a `*` next to the tab name when a tab has
unsaved changes.

A save writes the new file beside the old one and swaps them once it is
complete, so a full disk or a value the format refuses leaves the old file as
it was. A link is followed: the file behind it is saved and the link stays.
When a save cannot reach its place (a cloud object, a `.gz` that cannot be
packed again), the tab stays unsaved and Octa asks before it closes. A cloud tab
closed right after **Save** [waits for its upload](cloud-storage.md#saving-back).

## Format names

Save As names each format with a few words of purpose and lists the everyday
formats first; hover a name for one sentence on it. Batch convert and Split
into files use the same names. An opened `.xls` or `.xlsb` is saved as
`.xlsx`, the Excel format Octa writes. An `.xlsm` is
[saved into itself](#excel-xlsx-xlsm) and keeps its macros.

## Saving a big table

A save of a big table (more than about half a million cells) runs in
the background, so the window stays usable while the file is written:

- The status bar shows which file is being saved.
- That tab is read-only until the save is done, and sorting it waits
  too. The other tabs work as usual.
- Octa hands the rows to the writer a slice at a time. For CSV, TSV and
  Parquet that is all the extra memory the save needs. Every other
  format (Excel, JSON and the rest) is written from a copy of the table
  put together in the background, so it needs about as much memory
  again as the table takes.
- A backup and an [earlier version](earlier-versions.md) of the file, when
  either is switched on, are copied in the background first. If that
  copy fails, nothing is written.
- The file is replaced only once every row is written. If the table
  changes before then, for example because another file was opened into
  the tab, the save stops and the file stays as it was. Closing the tab
  stops the save the same way.
- The tab counts as unsaved until the save is done, so quitting before
  then asks first, as for any unsaved tab.
- **Save** in the close or quit question saves in the background too,
  and the tab closes, or Octa quits, once the save worked. If it fails,
  the tab stays open with its changes.

Saves into a SQLite, DuckDB or GeoPackage file change that file in place
and are written while the window waits.

## When the file changed underneath you

Octa remembers each open file's modification time and size, and checks
them again before **Save** writes over that file.

If something else has rewritten the file since you opened it, a nightly
job, an export, a colleague on a shared drive, Octa stops and asks
rather than replacing their version with a snapshot taken before it
existed:

- **Save anyway** writes your version over the file, which is the right
  answer when you know your copy is the one that matters.
- **Reload** throws away your unsaved edits and reads the file from disk
  again, the same as Ctrl+R.
- **Cancel** touches nothing. The tab keeps your edits, so you can copy
  what you need out of it, or **Save as** to a second file and compare
  the two.

Only **Save** is guarded. **Save as** writes wherever you point it,
because you just chose that path in the file dialog and the dialog asked
about overwriting itself. A file that has been *deleted* is not a
conflict either: saving recreates it.

[Auto-save](auto-save.md) never raises this prompt. It skips a tab whose
file changed and leaves the question for your next manual save.

## When only part of the file is loaded

Octa stops reading at the
[initial-load row cap](large-files.md), so a very large file is open as a
window onto itself. **Save** writes the rows it holds over the source
path, which for such a file would delete every row that was never read,
silently and with a success message.

So that one save asks first, naming the numbers:

- **Load all rows** reads the whole file with the limit lifted, and then
  you save normally. On a big file that costs time and memory.
- **Save anyway** writes only the loaded rows over the file. The rest is
  gone. This is right when you deliberately opened a slice.
- **Cancel** touches nothing.

**Save as** asks too, before its file picker. It loses nothing from the
source, but the new file would hold only the loaded rows: an 18 million
row CSV saved as Parquet would quietly become a Parquet of its first 5
million. **Load all rows** and **Cancel** work as above; **Save anyway**
goes on to the file picker and writes the slice. A
[large-file](large-files.md) tab offers no **Load all rows**, since its
rows stay on disk.

## Rounding on save

[Per-column number formats](table-view.md#number-display-separators-and-rounding)
are display-only: the in-memory table keeps full precision. If you set
a rounding format (fixed decimals) on any column and then **Save** or
**Save as**, Octa asks how the file should be written:

- **Save rounded values** writes the rounded numbers shown
  in the table.
- **Save full precision** writes the original, un-rounded
  numbers.
- **Cancel** aborts the save.

Either way the in-memory table stays at full precision, so the choice
only affects the bytes on disk. Tabs without a rounding format save
directly with no prompt, and so does a Save
[into the workbook you opened](#excel-xlsx-xlsm), which always writes the
full values.

## Time zones

A [date and time column can name a time zone](change-column-type.md#time-zones),
`Timestamp(UTC)` for example. Parquet, Arrow, DuckDB and Lance files keep it.
Every other format, Excel and CSV included, has no place for it. A save to one
of those asks what should happen to the time zone of these columns:

- **Keep the date and time, lose the time zone** writes the date and time as
  you see it. The file no longer says which time zone it is in.
- **Keep as text with the time zone** writes text such as
  `2020-07-01 07:35:48 UTC`. Nothing is lost, but other programs read it as
  text and not as a date. The column in your tab stays a date and time.
- **Put the time zone in a column of its own** writes the date and time and
  adds a text column with the time zone after the last column. You type its
  name; Octa suggests the name of the date column with `_zone` at the end.

| Choice                  | `pickup`                       | `pickup_zone` |
|-------------------------|--------------------------------|---------------|
| Lose the time zone      | 2020-07-01 07:35:48 (a date)   |               |
| Text with the time zone | 2020-07-01 07:35:48 UTC (text) |               |
| A column of its own     | 2020-07-01 07:35:48 (a date)   | UTC           |

Nothing is chosen for you, and **Save** stays grey until you choose.
**Cancel** writes nothing. Octa remembers the answer for this tab and this
file, so the next Ctrl+S does not ask again. The first and the third choice
change the tab as well, since it stands for the file. Ctrl+Z takes that back.

**Do not ask again** makes the answer permanent. You can also pick one under
[**Settings > Saving files > Time zones a file cannot hold**](../reference/settings.md#saving-files),
together with the ending of the zone column's name. **Ask every time** is the
default.

Save with password, Export workbook, Split into files and the SQL panel's
export ask the same question, the first three in their own window. Some things
never ask:

- A sheet you opened whose zoned column you did not touch. It stays as the
  sheet has it.
- [Auto-save](auto-save.md). It leaves the tab unsaved until you answer once.
- [Batch convert](batch-convert.md#time-zones), the
  [command line](../cli/convert.md#time-zones) and the MCP tools. They have an
  option for it and say which columns lost their time zone.
- A [large-file](large-files.md) tab, which writes the offset behind every
  date and time of a CSV.
- Save to database, which stores the right moment in UTC, also for values
  that show their own offset.

<a id="offsets"></a>**Times that still show their offset.** A CSV keeps a
value such as `2020-07-01T09:35:48+02:00` the way the file wrote it, so saving
it as CSV or another text format changes nothing. Parquet, Arrow, DuckDB,
Lance, Excel, ODS, Avro, ORC, SPSS and dBASE store real dates, and a column of
real dates has one time zone:

- **Every value has the same offset**: the column becomes a date and time in
  that time zone, `Timestamp(+02:00)`. Excel, ODS, Avro, ORC, SPSS and dBASE
  cannot hold the time zone and ask the question above.
- **The offsets differ, or some values have none**: the column is written as
  text, every value as it was. [Change type](change-column-type.md#time-zones)
  turns it into dates in UTC if you want that instead.

## Values that do not fit their column

You can type `n/a` into a column of numbers, and Octa keeps it. Most formats
keep it too. In a Parquet, Arrow or ORC file every column has one type, and a
value of another kind has no place there: its cell would be empty. So a save to
one of those asks first and lists what is at stake:

| Column  | Type     | Cells | First value |
|---------|----------|-------|-------------|
| `price` | `Int64`  | 12    | n/a         |
| `day`   | `Date32` | 1     | next week   |

- **Save anyway** writes the file and leaves these cells empty. Your tab still
  shows the values. Octa remembers the answer for this tab, so the next Ctrl+S
  asks only when the list changes.
- **Cancel** writes nothing. To keep the values, turn the column into text with
  [Change type](change-column-type.md) and save again.

Typical cases are text in a column of numbers, dates or true/false, `2.5` in a
column of whole numbers, and a number too large for a small type such as
`Int8`. An empty text or one of spaces alone does not count. A decimal column is
stricter: a value that does not fit it
[stops the save](../getting-started/supported-formats.md#at-a-glance-matrix).

Some things cannot ask and tell you afterwards instead. Save with password,
Split into files, Harmonise, Batch convert and the SQL panel's export put a
message above the table, and a database export says it in its window. The
[command line](../cli/convert.md#values-that-do-not-fit) prints a warning, the
[MCP tools](../mcp/limits-and-truncation.md) answer with `cells_left_empty`.
[Auto-save](auto-save.md) leaves the tab unsaved until you answer once.

## What every new Excel file carries

This section and the next are about an `.xlsx` that Octa writes as a whole:
Save as, Export workbook and conversions. **Save** on a sheet you opened
writes [only your changes into the workbook](#excel-xlsx-xlsm) and leaves its
look alone.

Four things go into every such file, whatever the formatting switch below
says, because they are what makes a workbook usable rather than what makes
it pretty:

- **Real dates.** A date or timestamp column is written as an Excel date,
  not as text, so it sorts, filters and formats as a date in the
  spreadsheet. A value that cannot be parsed falls back to text rather
  than failing the save, so one piece of junk in a date column does not
  cost you the file.
- **Column widths.** The widths you set on screen come across as they
  are. A save with no view behind it (the command line, the assistant,
  batch convert) uses Excel's autofit instead. A sheet over 500,000 rows
  is streamed to keep memory flat and keeps Excel's default widths.
- **A bold header row and a filter row.** The header is bold and the
  data range gets an autofilter, so the drop-down arrows are there when
  the file opens.
- **Clickable links.** A cell holding a bare `http://` or `https://`
  address is written as a hyperlink. Excel allows 65,530 links per sheet;
  past that the rest stay plain text, because a file over the limit will
  not open at all.

[Data-validation rules](data-validation.md) come across too, as real
Excel validation, so the workbook rejects bad input instead of only
colouring it red in Octa. **In range**, **Not empty** and **Max length**
have Excel equivalents; **Matches pattern** and **Unique** do not, and
are skipped rather than approximated by something that would check
a different thing.

## Formatting in Excel files

Colour marks, [conditional formatting](conditional-formatting.md) colours,
[frozen columns](table-view.md#freeze-columns) and per-column
[number formats](table-view.md#number-display-separators-and-rounding) are
display-only everywhere else, but `.xlsx` can hold all four. Carrying them
across is **off by default**, since most saves are meant as plain data.

Turn it on under **Settings → Saving files → Write options → Excel → Include formatting in
Excel files**. Independently of that switch, saving a tab that actually
carries any of the four to a new `.xlsx` asks once:

- **Include formatting** writes the colours, the frozen columns and the
  number formats into the workbook.
- **Plain data** writes the values alone.
- **Do not ask again** stores your answer as the Settings default, so later
  Excel saves go straight through.

Only `.xlsx` is affected. Every other format, `.ods` included, writes plain
data and never asks.

This travels one way. Opening the saved workbook back in Octa reads the values
alone: the reader does not import colours, frozen panes or number formats, so
a round-trip through Octa loses them. The formatting is there for whoever
opens the file in a spreadsheet.

### What Excel cannot say the same way

Most conditional rules cross over as **live** Excel rules, which keep working
when you edit the sheet in Excel. Three kinds cannot, and their colours are
**painted** onto the cells matching today instead. A painted colour is a
snapshot: it stays put when the cell changes in Excel.

- **Ordering comparisons over text** (greater than, less than and so on with
  a non-numeric value). Excel orders text by locale collation, Octa by plain
  character order, so a live rule would colour different cells.
- **Case-sensitive equality or contains rules.** Excel's own equality and
  `SEARCH()` are always case-insensitive, so a live rule would colour more
  cells than Octa does.
- **Every rule after the first painted one.** Octa applies rules
  first-match-wins, but in Excel a live rule always beats a cell's own fill,
  with no notion of order between the two. Painting the remainder is what
  keeps the file agreeing with the screen. Rules before the first painted one
  stay live.

Excel takes an empty cell for 0, Octa does not. Where that would colour other
cells, as with `less than 100`, the rule is written as a formula that leaves
empty cells out.

One further difference is accepted rather than engineered around: a number
stored as text equals the number in Octa, but not in Excel.

## Write options

How a file is written is configurable, separately from what is written.
The defaults live under [**Settings → Saving files → Write
options**](../reference/settings.md) and apply to every save, export and
conversion, including [command-line](../cli/convert.md) conversions that
do not name `--compression`, `--row-group-size` or `--encoding` explicitly. [Batch
Convert](batch-convert.md) shows the same controls in its own **Write
options** expander, where they apply to that run only.

Inside **Write options** the controls are grouped into one expander per
format, **Parquet**, **CSV / TSV** and **Excel**, since no control applies
to more than one of them. Open the group for the format you are writing.

Parquet is compressed with **zstd** unless you choose otherwise.
Uncompressed Parquet is only about 1.6x smaller than the same data as
CSV, where zstd reaches roughly 5x, and it costs about 1% more write time
and 3% more read time. The [File internals](file-internals.md) view
reports the codec of any file you open, so you can check what you got.

### Parquet write options

| Option                            | Default        | What it does                                                                                                                                                                                                                                          |
|-----------------------------------|----------------|-------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| Compression                       | `zstd`         | Codec for the file. `zstd` is the best size for the cost; `uncompressed` writes fastest and largest.                                                                                                                                                  |
| Rows per row group                | writer default | Larger groups scan faster; smaller groups let readers skip more precisely.                                                                                                                                                                            |
| Dictionary encoding               | on             | Stores repeated values once. Much smaller files when a column has few distinct values.                                                                                                                                                                |
| Column statistics                 | on             | Writes min/max per chunk. Without them a query engine cannot skip row groups and reads everything.                                                                                                                                                    |
| Durations as integer microseconds | off            | Writes a Duration column as whole microseconds, read the same way by every tool. Off writes Arrow durations: pyarrow, polars and Octa read them as durations, DuckDB and Spark as integers. See [Times and durations](times-and-durations.md#saving). |

### CSV / TSV write options

These are the defaults for files written without the Save as window: the
command line, batch convert and the SQL panel's export. Save as to a `.csv`
asks instead, see [Saving a CSV](#saving-a-csv). The character set also
applies to text and fixed-width files.

| Option        | Default          | What it does                                                                                                                            |
|---------------|------------------|-----------------------------------------------------------------------------------------------------------------------------------------|
| Delimiter     | the format's own | Applies to CSV. Left at a comma, each file keeps the delimiter it was opened with; a `.tsv` writes tabs whatever this says.             |
| Quoting       | only when needed | Or quote every field, or suppress defensive quoting.                                                                                    |
| Line endings  | LF               | Switch to CRLF for consumers that require Windows line endings.                                                                         |
| Header row    | on               | Turn off to write data only.                                                                                                            |
| Decimal mark  | point            | Or comma (`1234,56`). A file opened with decimal commas keeps them either way.                                                          |
| Character set | UTF-8            | How the letters are stored. **UTF-8 for Excel (with BOM)** replaces the old byte order mark box. See [Character sets](#character-sets). |

### Excel write options

Four switches, all off by default. They apply to a new `.xlsx`. A Save
[into the workbook you opened](#excel-xlsx-xlsm) keeps that file's own
formulas, formatting and properties, so they change nothing there.

**Include formatting in Excel files** is covered in full under
[Formatting in Excel files](#formatting-in-excel-files) above.

**Keep Excel formulas when saving** writes the formulas an `.xlsx` was read
with back into the saved file, instead of the values Octa is showing. It is off
by default for a reason worth knowing: **Excel recalculates a formula when it
opens the file**, so the number in the saved workbook can end up different from
the one you were looking at. Octa writes the value it has as the formula's
cached result, so a tool that reads the file without evaluating formulas still
sees the right number.

Two things retract a formula whatever this switch says, because keeping them
would put a wrong answer in the file:

- **A cell you edited.** Your value is what you meant; a formula that would
  recompute over it is no longer true.
- **A table whose rows or columns you moved, added or deleted.** A formula says
  `=B2*C2`, and inserting a row changes what `B2` points at. Octa cannot
  rewrite the references, so it drops every formula rather than keep ones that
  now mean something else.

Reading a formula needs no setting at all: hover a computed cell to see it, or
open the [Record view](view-modes/record.md), which lists it beside the
field.

**Document properties** stamps the workbook with a title (the file name) and
Octa as the author. Off by default because it writes the file name into the
file's own metadata, where it travels with the file to whoever you send it to.

**Write as an Excel table** writes the data as a real Excel table object
instead of a plain range with a filter row, so the sheet gets a name, a
structured reference and a table style. Off by default because a table style
paints its own row banding, and that fights a conditional-format colour
carried over from Octa; with the switch off the two never collide. The table
replaces the autofilter rather than sitting on top of it.

Apart from the Parquet codec, which is `zstd`, the defaults reproduce
exactly what Octa wrote before these options existed. Formats other than
Parquet, CSV, TSV and `.xlsx` ignore them.

**Save as** uses the Settings defaults, apart from what its own window asks
for a text file (separator, decimal mark, character set, see
[Save as: the questions](#save-as-the-questions)). Use Batch Convert
(or the CLI flags below) when you want to override the rest for one run.

On the command line the same two Parquet knobs are `--compression` and
`--row-group-size`, on both [`--convert`](../cli/convert.md) and
[`--batch-convert`](../cli/batch-convert.md). **Leaving them off uses
these same Settings**, so a conversion in the terminal writes the same
file the app would. A machine with no settings file, such as a container
or a CI runner, falls back to the built-in defaults. The character set is
`--encoding` (with `--replace-unstorable`), see
[`--convert`](../cli/convert.md#character-set).

## File-format families

### Text formats (CSV / TSV / fixed width / JSON / JSONL / XML / TOML / YAML / Markdown / Plain Text)

Straightforward whole-file rewrite. The current table content
replaces the file on disk.

- **CSV** preserves the **original delimiter** it was opened with
  (comma / semicolon / pipe / tab), its decimal commas and its byte
  order mark. Octa detects them on open and reuses them on save.
- **TSV** always uses tab.
- **Fixed width** pads every value to its column's width, see
  [Saving a fixed-width file](#saving-a-fixed-width-file).
- **JSON** writes a pretty-printed array of objects keyed by column
  name.
- **JSONL** writes one object per line.
- **Markdown** writes a document back line for line; a table of several
  columns becomes a Markdown table with the column names as its heading.
- **TOML and YAML** write numbers as floats, and a number with more
  digits than a float holds as quoted text, so no digit is lost; see
  [Exact numbers](exact-numbers.md#known-limits).
- Quote / escape behaviour for CSV is fixed RFC 4180 on write
  regardless of the
  [Raw text view](view-modes/raw-text.md) display options
  (those only affect viewing; see
  [CSV Quote / Escape](../reference/csv-quote-escape.md)).

### Columnar / data-science (Parquet / Arrow / Avro / ORC)

Whole-file rewrite with the table's current schema. Column types
must round-trip through the format's type system; for unusual types
Octa picks the closest match. A decimal column stays a decimal in
Parquet, Arrow and Avro; ORC has none, so it gets a double when every
value is exact as one, else text (see [Exact numbers](exact-numbers.md)).

Parquet's compression and encoding choices use the defaults of the
`arrow`+`parquet` crates.

### Excel (`.xlsx`, `.xlsm`)

**Save writes into the workbook, not over it.** Octa remembers which cell of
which sheet each value came from. Save, and auto-save too, write only the
cells you changed back into those cells:

- A changed cell keeps its colour, font and number format, also when the
  table is sorted or filtered on screen.
- A row added at the end goes below the table's last row and takes the style
  of the row above it.
- A column added after the last one goes beside the table, its name in the
  header row.
- A renamed column changes its header cell. If the header belongs to an Excel
  table (**Insert > Table** in Excel), the table's column gets the new name too,
  and so does every formula in the workbook that uses it, such as
  `SUM(Sales[price])`.
- A column whose type you [changed](change-column-type.md) is written in its
  new type. Text turned into numbers becomes real numbers Excel can sum, and
  text turned into dates becomes real dates. A date going into a cell without
  a date format gets one, the rest of the cell's look stays. A formula stays a
  formula.
- A column with a time zone asks first, see [Time zones](#time-zones).
- Sorting rows or moving columns on screen changes nothing in the file.
- Everything else stays as it was: the other sheets, formulas, charts, pivot
  tables, defined names and macros. Excel recalculates the formulas when it
  opens the file. A formula cell you typed over becomes a value.
- What Octa changed while loading (trimmed spaces, numbers read from text) is
  not written back. Neither are Octa's own colours, frozen columns or number
  formats. The workbook keeps its own.
- The write runs in the background whatever the size, since rewriting a big
  sheet takes seconds. The status bar says which file is being saved, and the
  tab is read-only until it is done.

**When cells are not enough.** Deleting rows, inserting rows or columns between
existing ones, and removing columns change the shape of the sheet. Excel
then moves every formula that points there, and Octa cannot do that. So Save
says what changed and asks:

- **Save as a new file...** writes the table into another file. The workbook
  stays as it is.
- **Replace the whole workbook with this table** makes the table the only
  sheet. The other sheets, formulas, charts and colours are lost. It is not
  offered for an `.xlsm`, which would lose its macros.
- **Cancel** writes nothing. Your changes stay in the tab.

The same question comes when the file cannot take single cells: it is
protected with a password or saved as Strict Open XML, the sheet is no longer
in it, the cell you changed holds a formula that other cells share, a new
row or column would land on a filled cell below or beside the table, or a
column of an Excel table would get an empty name, the name of another of its
columns, or one longer than 255 characters.

[Auto-save](auto-save.md) never asks. It leaves such a tab unsaved, and the
status bar says why.

Three limits to know:

- **LibreOffice shows the old formula results at first.** Unlike Excel, it
  trusts the results stored in the file. Press Ctrl+Shift+F9 there to
  recalculate, or set **Tools > Options > LibreOffice Calc > Formula >
  Recalculation on File Load** to **Always**. Octa does not calculate either,
  so a formula column keeps its old values until Excel or LibreOffice has
  saved the file.
- An Excel table (Insert > Table in Excel) does not grow by itself when rows
  are added below it. Widen it in Excel.
- A date typed into a text column goes in as text.
  [Change the column's type](change-column-type.md) to get real dates.

**Save as** to another `.xlsx` writes the active tab as the only sheet,
`Sheet1`. From then on, Save writes into that file the same way. To put
several open tabs into one workbook, one sheet each, use **File > Export
workbook...**.

`.xls`, `.xlsb` and `.xlm` files open too, but are saved as `.xlsx`. Octa
opens **every sheet** of a workbook, see
[Supported Formats](../getting-started/supported-formats.md#excel-multi-sheet-workbooks).

The command line, the MCP tools and batch convert always write whole files.

### OpenDocument Spreadsheet (`.ods`)

Whole-file rewrite. ODS is handled by Octa's dedicated
[`ods_reader`](https://github.com/thorstenfoltz/octa/blob/master/src/formats/ods_reader.rs)
module: reads go through `calamine`, writes hand-roll a minimal
OpenDocument Spreadsheet 1.2 package (`mimetype` + `META-INF/manifest.xml`

- `content.xml`, zipped). Numbers and booleans are emitted with
typed `office:value`/`office:boolean-value` attributes; everything
else round-trips as strings.

Octa writes one sheet, so saving over an `.ods` that holds more asks first:
save as a new file, replace the whole file with this table, or cancel.

The ODS writer carries less ceremony than `.xlsx`: no styles, no
named ranges, no chart support. If you need those, save as `.xlsx`
instead.

### Statistical (SPSS / Stata)

Whole-file rewrite. SPSS uses `ambers` for write; Stata uses `dta`.
Value labels, formats, and variable labels are preserved when they
round-trip through `DataTable`'s type system; missing-value codes
become `null`.

Both keep every number as a floating-point one. A number column with a value
that does not fit (a whole number past 9,007,199,254,740,992, a decimal with
more than about 15 digits, text typed into it) is written as text, so nothing
is rounded or dropped. A text longer than a cell can hold, 2,045 bytes in
Stata and 32,767 in SPSS, stops the save and names the column.

### SAS transport (XPT)

Whole-file rewrite of one dataset. Version 5 is written when the table
fits it (column names up to 8 characters, text up to 200 bytes), else
version 8. Column names that are not SAS names are refused, and a file
holding several datasets is not overwritten. See
[SAS transport files](../getting-started/supported-formats.md#sas-transport-files).

### DBF (dBase)

Whole-file rewrite. The DBF type system is more constrained than
`DataTable`, so Octa rejects `Binary` columns up front (DBF has no
generic binary type) and widens `Int64` / `UInt64` to wide Numeric
because DBF Integer is i32.

dBASE has no empty whole number and no empty date and time. A whole-number
column with an empty cell is written as Numeric, a date-and-time column with one
as text, so the cell stays empty. A number the format would round is written as
text too, and a text of more than 254 bytes stops the save and names the column.

Field names must be ≤ 10 ASCII bytes (DBF spec). Octa will fail the
save with a clear error if a column name is too long; rename in
Octa first.

### Column names a format refuses

Avro allows letters without accents, digits and `_` in a column name, and XML
allows no spaces and no digit at the start. JSON, JSON Lines, YAML, TOML, XML,
Avro, SPSS, dBASE and SAS transport find a value by its column's name, so they
cannot hold two columns of the same name. Octa does not rename a column for you:
the save stops, names the column, and the old file stays as it was. Rename the
column and save again.

### Jupyter notebooks

A notebook holds cells, not a table, so only a table with the columns `Type`
and `Source` can be saved as `.ipynb`. Any other table is refused.

### Database files (SQLite / DuckDB / GeoPackage)

This is where the save story gets interesting. **DB saves are
diff-based, never overwrite.**

On open, Octa snapshots:

- Every row's `rowid` (SQLite, GeoPackage) or synthetic `__octa_row_id`
  (DuckDB). A SQLite table made `WITHOUT ROWID` is followed by its
  primary key instead. A DuckDB table gets its column at the first
  save, never on open. Rows another program adds later have no value
  there; they open as usual and the next save gives them one.
- Every row's original cell values.
- The table's column schema.

On save:

1. **DELETE** every original `rowid` missing from the current
   `row_tags` (i.e. rows the user deleted in Octa).
2. **INSERT** every row whose tag is `None` (i.e. rows the user added
   in Octa).
3. **UPDATE** only rows whose content differs from the original
   snapshot, and in them only the cells you changed. Everything else
   stays in the file exactly as it was.

All in **one transaction**. If a row you changed is no longer in the
file, because another program deleted it since you opened it, the save
stops, names the row and writes nothing.

!!! warning "Column changes are refused by default"

    DB save compares the **current column names** to the **original
    column names**. If they differ (a column was added, renamed,
    deleted, or reordered), the save is refused before touching the
    file, as long as **Refuse column changes in database files** is on
    under [**Settings -> Databases**](../reference/settings.md#databases). It is
    on by default, because it protects whatever else reads the file
    from a column suddenly disappearing or being renamed. Switched off,
    Octa asks how to carry the change into the file before saving.

    A column whose values look like dates or numbers but are stored as
    text stays text when the file opens, so it never counts as a column
    change. Use **Columns > Detect dates** or **Change type** to turn
    it into one on purpose.

The diff-on-save flow means:

- Editing one cell in a 1M-row database table writes one UPDATE, not
  1M.
- New rows get auto-generated `rowid` / sequence values from the
  engine.
- Deleted rows are remembered until save, and undo restores them
  including their original `rowid`.

For GeoPackage specifically, geometry columns round-trip through
WKB. The [Map view](view-modes/map.md) isn't wired to GeoPackage
geometries yet; only GeoJSON triggers the Map view today.

### Read-only formats

| Format                                    | Why                                                                                        |
|-------------------------------------------|--------------------------------------------------------------------------------------------|
| **SAS** (`.sas7bdat`)                     | `sas7bdat 0.2` is read-only.                                                               |
| **Microsoft Access** (`.mdb`, `.accdb`)   | `jetdb` is read-only.                                                                      |
| **QlikView data** (`.qvd`)                | Read-only by design.                                                                       |
| **R Datasets** (`.rds`, `.rdata`, `.rda`) | `rds2rust` is read-only and Octa only handles the single `data.frame` case anyway.         |
| **HDF5** (`.h5`, `.hdf5`, `.hdf`)         | `hdf5-reader 0.4` is read-only.                                                            |
| **MATLAB** (`.mat`)                       | Read-only by design.                                                                       |
| **NetCDF v3** (`.nc`)                     | `netcdf3 0.6` is read-only in the upstream crate.                                          |
| **EPUB** (`.epub`)                        | Read-only by design; the [EPUB reader view](view-modes/epub-reader.md) is a viewer.        |
| **GeoJSON** (`.geojson`)                  | Read-only for now; the [Map view](view-modes/map.md) doesn't currently write back changes. |

To export from a read-only format, use **Save as…** and pick a
writable format (CSV, Parquet, etc.).

## Save as across formats

**File → Save as…** routes through `FormatRegistry`: pick any file
extension that Octa can write and the appropriate writer handles
the conversion. Same as the CLI's
[`octa --convert`](../cli/convert.md).

If you try to Save as into a **read-only target** (`.sas7bdat`,
`.rds`, etc.), the dialog accepts the path but the save fails
loudly with *"format X does not support writing"*.

## Save as: the questions

After you pick a file, **Save as** asks only what applies, all in one small
window, and then writes:

- **Which rows should go into the file?** Only while a text search or a
  [column filter](search-and-filter.md#column-filter) hides rows. **All rows**
  writes the whole table. **Only the rows you see** writes just the rows that
  match right now; the status bar then says *"Exported N filtered rows to
  {path} (in-memory table unchanged)"*.
- **Open the new file after saving.** On (the default), you carry on in the new
  file: the tab moves to it, or, when only the rows you see were saved, a new
  tab opens it. Off, the new file is only written, and the tab stays on its own
  file with its unsaved changes still unsaved.
- **How a text file is written**, for a `.csv`, `.tsv`, text or fixed-width
  file: the separator (CSV only), the decimal mark (not for plain text) and the
  [character set](#character-sets). See [Saving a CSV](#saving-a-csv).
- **How wide each column is**, for a fixed-width file (`.fwf`, `.prn`). See
  [Saving a fixed-width file](#saving-a-fixed-width-file).

Both questions can be turned off under **Settings > Saving files**. Each has an **Ask
every time** box and a choice next to it: untick the box and that choice is
used without asking. Ticked, the choice is the answer the question starts at.

Regular **Save** (Ctrl+S) never asks and is unaffected by filters: it always
writes the full table back to its own file, so a search or filter can never
cost you rows on disk.

## Saving a CSV

A CSV file is plain text with a separator between the values, and the program
that opens it has to expect the same separator, or everything lands in one
column. So a **Save as** to a `.csv` asks, in plain words:

| Separator    | Who expects it                                                         |
|--------------|------------------------------------------------------------------------|
| Comma        | The international standard. Most programs and websites expect it.      |
| Semicolon    | Spreadsheet programs in Germany, France and most of Europe.            |
| Tab          | A good choice when the values themselves contain commas or semicolons. |
| Vertical bar | Some databases and data tools.                                         |

Below it you choose how decimal numbers look, `1234.56` or `1234,56`, and the
[character set](#character-sets). A preview shows the first lines exactly as
they will be written. If a spreadsheet later shows
everything in one column, the separator was the wrong one: save again with the
other.

The choices start at the file's own when the tab was opened from a CSV, and
otherwise at what is usual for your language (semicolon and decimal comma for
the European languages Octa speaks). Only real numbers get the decimal comma;
text that merely looks like a number is written exactly as it is. Choosing a
comma for both the separator and the decimal mark is allowed, the numbers are
then put in quotes, and the window says so.

A plain **Save** writes a CSV back the way it came: its separator, its decimal
commas when Octa read its numbers the [European way](editing.md#european-number-formats)
(`1.234,56`), its character set, and its byte order mark when it had one. A
German CSV opened, edited and saved therefore stays a German CSV.

## Saving a fixed-width file

A fixed-width file has no separator: every column takes the same number of
characters on every line, and values are padded with spaces to fill it. Banks,
payroll offices and older systems often send a layout sheet that says exactly
how wide each column is. A **Save as** to a `.fwf` or `.prn` asks for that
layout under **Columns**, one line per column:

- **Width**: how many characters the column takes. It starts at the longest
  value or name in the column, so nothing is cut.
- **Left** or **Right**: which edge of the column the values sit on. Numbers
  start on the right, everything else on the left.
- **Fill with zeros**: fills the free space of a right-aligned column with
  zeros instead of spaces (`00042`), as some bank and payroll formats want. A
  minus sign stays in front (`-0042`).

Below them, **Write a header line** puts the column names on the first line,
and **One space between columns** keeps the columns apart. Both are on, so
Octa and other programs can find the columns again when they read the file.
Switch them off when a layout sheet gives every position. The **Preview** shows
the first lines as they will be written, under a dotted line that counts the
positions (`1...5....10`), so you can check them against the layout sheet.

A plain **Save** of a fixed-width tab uses the automatic widths, with the
header and the gaps, so it reads back as it was.

A line break inside a value or a column name would start a new line and move
every line after it, so it is written as a space.

### Values longer than their column

A value longer than its column would push every column after it out of place.
So when one is too long (or a column name, with the header on), **nothing is
written** and your file stays as it was. A window lists the values, each with
its row, column and how many characters it has against the room there is, up to
50 of them and how many more there are. **Copy list** copies them all. Then:

- **Cancel** writes nothing. Make the column wider, or change the values.
- **Cut to fit** saves again with every answer you gave before, keeping the
  first characters of every value that is too long.

The same holds on the command line (`--fwf-widths`, `--fwf-cut`, see
[`--convert`](../cli/convert.md#fixed-width)) and over MCP (`fwf_widths` and
`fwf_cut` on [`convert`](../mcp/tools/convert.md) and
[`write_table`](../mcp/tools/write_table.md)).

## Character sets

A text file stores its letters in a character set. **UTF-8** stores every
letter of every language and suits almost every program, so it is the default.
Pick another only when the program reading the file asks for it:

| Character set                                                                                   | Who asks for it                                                                                                            |
|-------------------------------------------------------------------------------------------------|----------------------------------------------------------------------------------------------------------------------------|
| UTF-8 (recommended)                                                                             | Almost every program and website.                                                                                          |
| UTF-8 for Excel (with BOM)                                                                      | Excel on Windows, which shows `ä` as `Ã¤` in a UTF-8 file without the invisible marker (the byte order mark) at its start. |
| UTF-16 (Excel's Unicode text)                                                                   | What Excel writes as Unicode text.                                                                                         |
| Western European (Windows-1252, ISO-8859-15)                                                    | Older programs in Western Europe and the Americas.                                                                         |
| Central European (Windows-1250)                                                                 | Older programs in Poland, Czechia, Slovakia, Hungary, Slovenia, Croatia.                                                   |
| Cyrillic (Windows-1251)                                                                         | Older programs in Russia, Ukraine, Bulgaria, Serbia.                                                                       |
| Greek, Turkish, Baltic (Windows-1253, 1254, 1257)                                               | Older programs in those countries.                                                                                         |
| Japanese (Shift_JIS), Chinese simplified (GB18030), Chinese traditional (Big5), Korean (EUC-KR) | Older programs in East Asia.                                                                                               |

The picker is in the Save as window for a `.csv`, `.tsv`, text or fixed-width
file, and under **Settings > Saving files > Write options > CSV / TSV** for
files written without that window. It starts at the file's own character set
when the tab was opened from a text file, so a Windows-1252 CSV is saved as
Windows-1252 again, and at the Settings one otherwise. A plain **Save** keeps
the file's own character set without asking. When a file opens with the wrong
letters, **View > Reopen as > Character set** reads it again in the one you
pick, see [Supported formats](../getting-started/supported-formats.md#text-file-encodings).

### Characters that do not fit

UTF-8 and UTF-16 store every character, the others only their own. When a
value holds a character the chosen set cannot store (`ő` in Windows-1252, a
Chinese name in Western European), **nothing is written** and your file stays
as it was. A window lists those characters, each with its row and column (or
the column name it is in), up to 50 of them and how many more there are. The
lines can be selected, and **Copy list** copies them all. Then:

- **Cancel** writes nothing. Pick a character set that stores them, or change
  the values.
- **Save with the closest plain letter** saves again with every answer you gave
  before, writing `o` for `ő`, a straight quote for a curly one, `EUR` for the
  euro sign where it does not fit and `?` for anything without a plain letter.

The same holds on the command line (`--encoding` stops and lists, add
`--replace-unstorable` to write the plain letters) and over MCP (`encoding` and
`replace_unstorable` on [`convert`](../mcp/tools/convert.md) and
[`write_table`](../mcp/tools/write_table.md)).

## Unsaved-changes guards

Two checkpoints prevent accidental loss:

1. **Closing a tab** with unsaved changes triggers a confirmation
   dialog (Save / Don't Save / Cancel).
2. **Closing the window** (or quitting via menu) with any tab
   having unsaved changes triggers the same dialog, applied to all
   such tabs.

The **Don't Save** path discards every edit including structural
changes. The undo stack is **not** preserved across reloads.

## Exporting several tabs as one workbook

**File > Export workbook...** writes any number of open tabs into a single
`.xlsx`, one worksheet per tab. Tick the tabs you want, adjust the sheet names
if you like, and choose where to save.
A tab that holds only part of its source writes those rows, and a banner on the tab
says how many.

Sheet names start from the tab labels and are editable, because a tab label can
be long, repeated, or contain characters Excel refuses in a sheet name. Whatever
you leave is corrected before writing: at most 31 characters, no forbidden
punctuation, and duplicates numbered `Report`, `Report_2`. So the export cannot
produce a workbook Excel will not open.

Chart tabs and empty tabs are not offered, since they have no table to write.
The entry has no keyboard shortcut by default; assign one under **Settings >
Shortcuts** if you use it often.

Headless, the same thing is `--to-workbook` (see the [CLI overview](../cli/index.md)):

```bash
octa --to-workbook report.xlsx sales.csv returns.parquet stock.json
```

Sheet names come from the file stems. Agents can do it with the [`write_workbook`](../mcp/tools/write_workbook.md)
tool, which takes an explicit `name` per sheet.

A workbook can also carry a **native Excel pivot table** over its first sheet:
the Pivot dialog's **Save as Excel pivot...**, `--pivot-on` with
`--to-workbook`, or `pivot` on `write_workbook`. See
[Pivot](pivot.md#save-as-an-excel-pivot-table).

## Command line and MCP

The same job without the GUI:

- MCP: [`convert`](../mcp/tools/convert.md), [`write_table`](../mcp/tools/write_table.md)

## See also

- [Earlier versions](earlier-versions.md) keeps the version a save
  replaces, if you turn it on.
- [Editing](editing.md) covers what counts as a change.
- [Supported formats](../getting-started/supported-formats.md) is
  the full format matrix.
- [`octa --convert`](../cli/convert.md) drives the same writers
  from the CLI.
