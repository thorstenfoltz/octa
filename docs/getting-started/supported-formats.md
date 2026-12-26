# Supported Formats

Octa reads over 40 file formats out of the box, and about half are also
writable.
Unknown extensions fall back to the plain-text reader so you can
always open *something*.

## How formats are named

The save picker names each format with a few words of purpose, such as
"Excel workbook", and lists the everyday formats first. Hover a name for one
sentence on what the format is for. An opened `.xls` or `.xlsb` is saved as
`.xlsx` through Save As, the Excel format Octa writes.

## At-a-glance matrix

| Format                        | Extensions                                         | Read | Write |
|-------------------------------|----------------------------------------------------|:----:|:-----:|
| **Parquet**                   | `.parquet`, `.parq`, `.pq`                         |  ✅   |   ✅   |
| **CSV / TSV**                 | `.csv`, `.tsv`, `.tab`                             |  ✅   |   ✅   |
| **JSON**                      | `.json`                                            |  ✅   |  ✅ †  |
| **JSON Lines**                | `.jsonl`, `.ndjson`                                |  ✅   |  ✅ †  |
| **Excel**                     | `.xlsx`, `.xls`, `.xlsm`, `.xlsb`, `.xlm`          |  ✅   |  ✅ *  |
| **ODS**                       | `.ods`                                             |  ✅   |   ✅   |
| **Arrow IPC / Feather**       | `.arrow`, `.feather`, `.ipc`                       |  ✅   |   ✅   |
| **Avro**                      | `.avro`                                            |  ✅   |   ✅   |
| **ORC**                       | `.orc`                                             |  ✅   |   ✅   |
| **HDF5**                      | `.h5`, `.hdf5`, `.hdf`                             |  ✅   |   ❌   |
| **MATLAB**                    | `.mat`                                             |  ✅   |   ❌   |
| **NetCDF v3**                 | `.nc`                                              |  ✅   |   ❌   |
| **NumPy**                     | `.npy`, `.npz`                                     |  ✅   |   ❌   |
| **SQLite**                    | `.sqlite`, `.sqlite3`, `.db`                       |  ✅   | ✅ **  |
| **DuckDB**                    | `.duckdb`, `.ddb`                                  |  ✅   | ✅ **  |
| **GeoPackage**                | `.gpkg`                                            |  ✅   | ✅ **  |
| **Microsoft Access**          | `.mdb`, `.accdb`                                   |  ✅   |   ❌   |
| **SAS**                       | `.sas7bdat`                                        |  ✅   |   ❌   |
| **SAS transport** (XPORT)     | `.xpt`, `.xport`                                   |  ✅   |   ✅   |
| **QlikView data** (QVD)       | `.qvd`                                             |  ✅   |   ❌   |
| **SPSS**                      | `.sav`, `.zsav`                                    |  ✅   |   ✅   |
| **Stata**                     | `.dta`                                             |  ✅   |   ✅   |
| **R Datasets**                | `.rds`, `.rdata`, `.rda`                           |  ✅   |   ❌   |
| **DBF / dBase**               | `.dbf`                                             |  ✅   |   ✅   |
| **XML**                       | `.xml`                                             |  ✅   |  ✅ †  |
| **TOML**                      | `.toml`                                            |  ✅   |  ✅ †  |
| **YAML**                      | `.yaml`, `.yml`                                    |  ✅   |  ✅ †  |
| **Jupyter notebook**          | `.ipynb`                                           |  ✅   |   ✅   |
| **Markdown**                  | `.md`, `.markdown`, `.mdown`, `.mkd`               |  ✅   |   ✅   |
| **HTML**                      | `.html`, `.htm`                                    |  ✅   |   ❌   |
| **PDF** (tables)              | `.pdf`                                             |  ✅   |   ❌   |
| **Picture** (tables)          | `.png`, `.jpg`, `.jpeg`, `.webp`, `.tif`, `.tiff`  |  ✅   |   ❌   |
| **Word** (tables)             | `.docx`, `.docm`                                   |  ✅   |   ❌   |
| **Writer** (tables)           | `.odt`                                             |  ✅   |   ❌   |
| **E-invoice**                 | `.xml`, `.pdf` (XRechnung, ZUGFeRD, Factur-X)      |  ✅   |   ❌   |
| **SQL dump**                  | `.sql` (opt-in, see below)                         |  ✅   |   ❌   |
| **EPUB**                      | `.epub`                                            |  ✅   |   ❌   |
| **GeoJSON**                   | `.geojson`                                         |  ✅   |   ❌   |
| **Shapefile**                 | `.shp` (+ sibling `.dbf`, `.shx`)                  |  ✅   |   ❌   |
| **GPX**                       | `.gpx`                                             |  ✅   |   ❌   |
| **KML / KMZ**                 | `.kml`, `.kmz`                                     |  ✅   |   ❌   |
| **Delta Lake**                | table *directory* (`_delta_log/`)                  |  ✅   |   ❌   |
| **Apache Iceberg**            | table *directory* (`metadata/`)                    |  ✅   |   ❌   |
| **Lance**                     | dataset *directory* (`.lance`, `_versions/`)       |  ✅   |   ✅   |
| **MessagePack**               | `.msgpack`, `.mpk`                                 |  ✅   |   ❌   |
| **BSON**                      | `.bson`                                            |  ✅   |   ❌   |
| **Archive (zip / tar / tgz)** | `.zip`, `.tar`, `.tgz`                             |  ✅   |   ❌   |
| **Fixed-width (FWF)**         | `.fwf`, `.prn`                                     |  ✅   |   ✅   |
| **Log files**                 | `.log`, `syslog`, `access.log.1`                   |  ✅   |   ❌   |
| **Email / Mailbox**           | `.eml`, `.mbox`                                    |  ✅   |   ❌   |
| **Outlook**                   | `.msg`, `.oft`, `.pst`, `.olm`                     |  ✅   |   ❌   |
| **iCalendar / vCard**         | `.ics`, `.vcs`, `.vcf`                             |  ✅   |   ❌   |
| **Source code / config**      | `.py`, `.rs`, `.go`, `.ts`, `.js`, ... (see below) |  ✅   |   ✅   |
| **Plain text**                | anything else                                      |  ✅   |   ✅   |

\* **Excel**: Save writes your changes into the `.xlsx` or `.xlsm` you opened
and keeps its other sheets, formulas, charts and macros, see
[Saving](../usage/saving.md#excel-xlsx-xlsm). New files are always `.xlsx`,
and a legacy `.xls` or `.xlsb` is saved as one.

DuckDB's lists, vectors, structs and maps show as text, such as `[0.5, 1.5]`
or `{'x': 1}`, also in SQL results. You can edit them there, and a value that
no longer fits its column stops the save. Saved to another format, they are
written as that text.

A DuckDB `VARIANT` column, where every value has a type of its own, shows as text
too, but **can only be read**. The text does not say which type a value had, so a
save never writes the column: the values stay exactly as they are, and a new row
has none. If one of its cells was changed all the same, for example by a paste, the
save stops and says so. To edit such a column in a DuckDB file, change its type to
Text first. On a [connection](../usage/database-connections.md) it stays read-only.
Saved to another format, it is written as its text. A `VARIANT` column of a Parquet
file reads the same way and can be edited, and saving the file stores it as text.

Decimal columns keep every digit, and sort and sum as numbers. Parquet and Arrow
files get a real decimal column, and the other formats hold the digits as they
are. A value that does not fit the column, such as text typed into a cell or a
number too long for it, stops a save to Parquet or Arrow with an error, and digits
past the column's scale round. Numbers with a fraction in a text file are read
as exact decimals too, and sums add them without rounding: see
[Exact numbers](../usage/exact-numbers.md).

\*\* **Database writes** are diff-based and reject schema changes.
See [Saving](../usage/saving.md#database-files-sqlite-duckdb-geopackage)
for details.

† **Nested documents flatten.** See
[Round-trip fidelity](#round-trip-fidelity) below.

## Caveats and limitations by format

### Round-trip fidelity

Reading and writing a format does not by itself mean opening a file and
saving it gives you the file you started with.

Octa's working model is a flat table of typed cells. Whatever a format
carries beyond that is kept only where the reader and writer were built
as a matching pair. Where they were, it is deliberate and documented:

- **Excel** keeps cell formatting and formulas, both as opt-in write
  options. See [Write options](../usage/saving.md#write-options).
- **Jupyter notebooks** keep cell outputs when you save an edited
  notebook.
- **Markdown, source code and plain text** open as one row per line and
  are written back line for line, so editing prose or code in Octa is
  lossless. A table of several columns saved as text is written one row
  per line, its values separated by tabs, under a line of the column
  names; saved as Markdown it becomes a Markdown table. So does a table of
  one column from any other file, so its name is kept: only a Markdown or
  text document's own lines are written back as bare lines.
- **CSV and TSV** keep a text column as the file wrote it. A column holding
  any text, or numbers beside dates or `TRUE`, is a text column, and every
  value in it stays as written: `TRUE`, `1.50` and `1e3` stay that, as
  pandas and DuckDB read them, so such a file opened and saved is the file
  you started with. In such a column numbers sort as text and do not add
  up: change its type to a number to calculate with it.
- **Parquet, Arrow and ORC** have one type per column. A value of another kind,
  such as `n/a` in a column of numbers, would be empty in the file, so
  [Octa asks before it saves](../usage/saving.md#values-that-do-not-fit-their-column).
- **SQLite, DuckDB and GeoPackage** are edited in place with a diff, so
  everything you did not touch (other tables, indexes, views) stays as it
  was.

Where they were not, the loss is structural rather than a defect:

- **JSON, JSON Lines, XML, TOML and YAML** are nested document formats,
  and a table is not nested. Reading flattens nested objects into dotted
  column names (`address.city`); writing emits a flat array of records,
  or for XML a generic `<data><row>` document. Open a deeply nested
  configuration file, change it in the Table view, save it, and you get a
  table of it, not the original document. To keep the structure, edit the
  file in the [Raw view](../usage/view-modes/raw-text.md), which saves your
  text exactly as it stands, or, for JSON and YAML, in the
  [tree](../usage/view-modes/json-and-yaml-tree.md), which keeps the
  nesting and rewrites only the layout.
- **Numbers in YAML and TOML** are floating point by those formats' own
  rules (TOML's specification makes a float a 64-bit double, YAML's float
  is an approximation). A number past about 15 digits rounds on reading;
  such a number Octa saves is written as quoted text so no digit is lost.
  Quote it in the file to keep it exact. See
  [Exact numbers](../usage/exact-numbers.md#known-limits).
- **YAML text that older readers would retype** is written in quotes.
  Octa writes YAML 1.2, where `no`, `NO`, `12:30` and `1_000` are text, but
  YAML 1.1 readers such as Python's PyYAML read them as false, false, 750
  and 1000 (Norway's country code turned into false). Such a text, cell or
  column name, is quoted, as PyYAML itself writes it. Date columns stay
  unquoted, so those readers get dates. An edit in the
  [YAML tree](../usage/view-modes/json-and-yaml-tree.md#editing-in-place)
  keeps each text quoted or bare as the file had it, so Ansible's
  `become: yes` stays bare.
- **Excel** always writes `.xlsx` structure, whatever the extension you
  read (see the footnote above).
- **Times and durations** keep their type where the format has one
  (Parquet, Arrow, DuckDB, Excel, ODS, Avro and TOML clock times) and are
  written as their shown text elsewhere. See
  [Times and durations](../usage/times-and-durations.md#saving).
- **Lists, structs and maps** in Parquet, Arrow IPC, ORC and Avro show as
  text, and a save writes them as text.
- **Binary cells** stay bytes in Parquet, Arrow IPC, Avro, ORC, SQLite and
  DuckDB. Every other format writes them as the hex the table shows
  (`00 ff 0a`), and dBASE refuses them.
- **Dates, and dates with times**, keep their type in Parquet, Arrow IPC,
  DuckDB, Excel, ODS, Avro, ORC and Stata (Avro as `date` and `local-timestamp`,
  ORC as `DATE` and `TIMESTAMP`, Stata as `%td` days and `%tc` milliseconds,
  so a time keeps its milliseconds and no finer). A Stata file's own `%td` and
  `%tc` columns open as dates; weeks, months, quarters and years (`%tw` to
  `%ty`) stay numbers. A column holding a value that does not read
  as a date (text a change of type left behind) is written as text, so
  nothing is lost. An Avro `timestamp` written by another program is a moment
  and opens on the UTC clock.
- **An empty cell in TOML** leaves its key out of that row, since TOML has no
  empty value, so a number column with gaps reads back as numbers. A column
  that is empty in every row has nothing to write and does not come back.
- **XML** keeps the spaces at the start and end of a value. The indentation
  between elements is not a value, and neither are the line breaks round a
  value that stands on lines of its own.
- **Column names** that Avro, XML, dBASE or SAS transport cannot hold stop the
  save and are named, and so do two columns of the same name in most formats
  that are no grid (JSON, YAML, TOML, XML, Avro, SPSS, dBASE). See
  [Column names a format refuses](../usage/saving.md#column-names-a-format-refuses).
- **A line break in a fixed-width file** would start a new line and move
  every line after it, so a line break inside a value or a column name is
  written as a space.
- **SPSS** variable and value labels are read past, not carried: a `.sav`
  written by Octa has the data and the column names, not the study
  metadata the original carried.

The rule of thumb: if the thing you care about is the rows and columns,
Octa round-trips it. If the thing you care about is how the file was
arranged around them, open it, look, and save it somewhere else.

### Streaming readers (large files OK)

Parquet, CSV, and TSV all stream. Octa loads the first
`AppSettings.initial_load_rows` (default 2,000,000) rows and
continues loading the rest in the background as you scroll. You
can change the cap (or tick the **Unlimited** checkbox to load
every row up front) under
[**Settings → Performance**](../reference/settings.md#performance).
From the CLI, override per-invocation with `--rows N|all`. From
MCP, pass `unlimited: true` to a tool to lift the cap for that
single call. Multi-million-row files open without delay; the bottom
of the table fills in as you reach it.

Parquet files written with very many small row groups
(more than 32,767, which is common with Spark or streaming ingest
pipelines) exceed the native arrow-parquet reader's limit
(`Row group ordinal 32768 exceeds i16 max value`). Octa reads
those files through a DuckDB-backed reader automatically, with the same
schema and types and no user action required.

Files produced by **pandas** (`DataFrame.to_parquet`) embed the row
index as an extra column on disk (`__index_level_0__` by default,
or whatever you passed to `set_index`). Octa strips those columns
on read so the table view shows only the real data columns. Both
the Arrow schema metadata's `index_columns` entries and the
default `__index_level_0__` name are honoured, including on files
written by older pandas releases that didn't emit the metadata
block.

### SAS transport files

A `.xpt` (or `.xport`) file is the exchange format SAS writes
for other programs, and the one regulators such as the FDA ask for.
Octa reads and writes version 5 and version 8 files.

- A variable with a SAS date, datetime or time format opens as a date,
  a date and time, or a time. A time that runs past a day opens as a
  duration.
- SAS has one number type. A column opens as whole numbers when every
  value is whole, else as decimals.
- Missing numbers, including the special ones (`.A` to `.Z`, `._`),
  open as empty cells.
- A file holding several datasets offers them in the table picker.
- Variable labels are not read.

A version 5 file does not store its row count. Trailing rows holding
nothing but blanks are taken as padding, as SAS itself does, so a real
last row that is entirely blank text is not shown.

Saving writes one dataset, named after the file.

- Version 5, the one regulators ask for, is written whenever the table
  fits it: column names of at most 8 characters and text cells of at
  most 200 bytes. A table that does not fit is written as version 8
  (names up to 32 characters).
- A column name must be a SAS name: letters, digits and `_`, not
  starting with a digit. Octa refuses any other name and tells you
  which one, it does not rename the column for you.
- Dates, dates with times and times are written with the SAS formats
  `DATE9.`, `DATETIME19.` and `TIME8.`. True and false become 1 and 0.
  Empty cells become SAS missing values.
- A SAS number carries about 16 digits. A longer exact decimal is
  rounded to that.
- A file that holds several datasets is not overwritten, because that
  would delete the others. Save under another name.

### Microsoft Access databases

Read-only. Octa opens `.mdb` and `.accdb` files from Access 97 to
Access 2019 without Access or a driver installed, on every platform.

- The table picker lists the tables. System tables and hidden tables
  are left out, as are the columns Access hides.
- A Date/Time column opens as a date when no value has a time of day,
  else as a date and time.
- Currency and Decimal columns keep every digit.
- Yes/No opens as true and false.
- Attachments and multi-value fields open empty. Queries, forms and
  reports are not shown.
- A database protected with a password opens too. The app asks for the
  password, as it does for a protected zip, and can remember it in your
  keychain. The command line and the MCP server read it from the
  environment variable `OCTA_ACCESS_PASSWORD`. See
  [Password-protected files](../usage/protected-files.md).

### QlikView data files

Read-only. A `.qvd` file is one table saved by QlikView or Qlik Sense.

- Dates, timestamps, times and intervals open typed, from the field's
  number format or its `$date` / `$timestamp` tag.
- A field of numbers opens as whole numbers or decimals.
- Qlik can store a number together with the text it is shown as. Where
  that text says more than the number (`007`, `EUR 12.50`), the column
  opens as text, so you see what Qlik shows.

The whole file is read into memory.

### R datasets

Octa only handles the **single `data.frame` / `tibble`** case for
`.rds`. Workspace files (`.rdata` / `.rda` produced by `save()`) are
registered by extension but currently return an error pointing you
at `saveRDS()`, since `rds2rust` only accepts the `X\n` magic of
single-object RDS, not the `RDX2\n` workspace envelope.

Missing values in character columns now read correctly. Earlier versions
showed `NA_character_` as the literal text `NA`, which was impossible to
tell apart from a genuine `"NA"` value in your data; such cells are now
empty, like missing values in every other column type.

### HDF5

Octa uses a pure-Rust HDF5 parser (no system libhdf5 dependency).
Compound datasets (the layout pandas/PyTables write for DataFrames)
are decoded field-by-field. An array opens with one row per entry of its first
dimension, all further dimensions side by side as columns, and a single number
as one row. True/false values written by h5py open as true/false.

Every dataset is a table, however deep it sits in groups, named by its path
(`/sensors/temperature`). A file with one dataset opens it directly; with
several, the table picker lists them all (tick the ones to open). From the
command line, `--table /sensors/temperature` picks one where an action takes
`--table`, and without it the first dataset that reads is used; the MCP
tools `list_tables` and `read_table` (`table`) reach them the same way. A
dataset of a type Octa cannot read is still listed, and opening it says why.
pandas' default `to_hdf` (the fixed format) stores one frame as several
datasets (`axis0`, `block0_values` and so on), which show as separate tables.

!!! warning "HDF5 1.10+ vs older files"

    The upstream `hdf5-reader 0.2` library misreads **compound v1
    layouts** when members don't start on 8-byte boundaries.
    HDF5 1.10+ files with compound v3 (the default for h5py
    `libver="latest"` and modern pandas) parse correctly. Older
    pandas / pytables files may surface garbled columns.

### MATLAB

Read-only. Every variable in a `.mat` file is a table, offered in the table
picker; a plain open (and the command line without `--table`) shows the first
one that reads. Both layouts are read: version 5 (what MATLAB's `-v6` and
`-v7` write, compressed or not) and version 7.3, which is HDF5 inside.

| Variable                               | Becomes                                                    |
|----------------------------------------|------------------------------------------------------------|
| A number or true/false vector          | One column named after the variable                        |
| A matrix                               | Columns `c1`, `c2`, ...                                    |
| Text (a char array)                    | One row per text row                                       |
| A cell of single values                | One column (or `c1`, `c2`, ... for a two-dimensional cell) |
| A struct whose fields are equally long | One column per field, the usual way to keep a table        |
| A struct array of single values        | One row per element, one column per field                  |

MATLAB keeps every number as a double, so a column holding only whole numbers
opens as whole numbers, and `NaN` opens as an empty cell. MATLAB `table`,
`string` and `datetime` objects, class instances, sparse and complex
matrices, function handles and arrays of more than two dimensions are listed
but do not open; the message says which it is. Version 4 files are not read.

### NetCDF

Octa supports **NetCDF v3** only. NetCDF v4 files are HDF5 under
the hood, so open them with the [HDF5 reader](#hdf5) by renaming
the extension.

The reader groups all 1D variables sharing the largest dimension into
one table (each variable becomes a column). Multi-dimensional or
scalar variables are skipped, with a count surfaced in the file's
format label (e.g. *"NetCDF (3 multi-D vars skipped)"*).

### NumPy

Read-only. A `.npy` file holds a single array: a 1-D array opens
as one `value` column, a 2-D array as one column per column index
(`col_0`, `col_1`, ...), and higher dimensions flatten their
trailing axes into columns. A `.npz` file is a zip of named arrays
(what `numpy.savez` writes), so it opens as a multi-table source,
one table per array, picked from the table dialog. Structured /
record arrays are not supported.

### MessagePack and BSON

Read-only. Both are binary cousins of JSON, so Octa decodes them
and flattens them the same way as JSON: nested objects become
dotted columns (`address.city`) and a top-level array of objects
becomes one row per object. A MessagePack file holds a single
value; a `.bson` file may hold several documents back-to-back (the
shape `mongodump` writes), each becoming a row. Dates, ObjectIds
and other BSON-specific values render in MongoDB's relaxed extended
JSON form.

### PDF

Read-only. Octa finds the tables in the text of a PDF (invoices, bank
statements, reports) and lists them in the table picker as `Page 2,
table 1` and so on; pick one and it opens as a normal tab. A table is
text laid out in two or more aligned columns, and the lines just above
it (titles, headings) are left out.

**Scanned pages** are read by [text recognition](../usage/text-recognition.md)
once its models are downloaded; until then Octa names the pages it could
not read. See [Tables from PDFs](../usage/pdf-tables.md).

A ZUGFeRD or Factur-X PDF carries its invoice as attached data: the picker
lists the **Invoice** and **Invoice lines** tables first, see below.

### Pictures

Read-only. The tables in a PNG, JPEG, WebP or TIFF (every page of a TIFF)
are read by [text recognition](../usage/text-recognition.md) and listed
like a PDF's, `Page 1, table 1` and so on. Clean print scanned at 200 to
300 dpi works best; only the English alphabet is known. Octa is not
offered as the program for pictures in your file manager.

### Word and Writer

Read-only. **Every table of a Word (`.docx`, `.docm`) or Writer (`.odt`)
document becomes a table**, opening in its own tab like the sheets of a
workbook, up to **Word and Writer tables to auto-open** (5) and then a
picker. Tables are named after their captions, else `Table 1`, `Table 2`;
header rows name the columns, merged cells repeat their value, tracked
changes read as accepted. Old `.doc` files and password-protected files are
not read. See [Tables in Word and Writer files](../usage/word-and-writer-tables.md).

### E-invoices

Read-only. An XRechnung XML (UBL or CII syntax) or a ZUGFeRD 2 / Factur-X
PDF opens as two tables: **Invoice** (one row: number, dates, seller,
buyer, totals, bank account) and **Invoice lines** (one row per line).
Octa tells an invoice from other XML by its first element, so other `.xml`
files still open as XML. Amounts are exact, codes are given their names.
ZUGFeRD 1.0 is not read. See [E-invoices](../usage/e-invoices.md).

### HTML

Read-only. **Every `<table>` on the page becomes a table**, the way every
sheet of a workbook does: they open in their own tabs, subject to the same
auto-open cap and multi-select picker. A table with a `<caption>` is named
after it; the rest are `Table 1`, `Table 2`, and so on.

The parser is the same one browsers use, so the tag soup of a real page
parses like a page rather than failing like a strict XML document. Three
things worth knowing:

- **`rowspan` and `colspan` are expanded into repeated cells.** A cell
  spanning three columns becomes that value three times, because a grid
  with holes cannot be sorted or filtered.
- **A leading row of `<th>` becomes the header.** Without one the columns
  are numbered.
- **Nested tables are listed too**, and their text also stays in the cell
  that holds them. A table whose cells hold nothing but another table is a
  layout wrapper and is skipped, so an old-fashioned page does not turn
  into a single enormous cell.

Values arrive as text and are then promoted by the usual load passes, so a
column of numbers is a number column and
[dates are inferred](../reference/date-inference.md) as they are anywhere
else.

There is no separate download step: **File > Open URL** fetches the page
and hands it straight to this reader, so a Wikipedia article opens as its
tables. To see the markup itself instead, use **View > Reopen as > Text**.

### SQL dump

Read-only, and **off by default**. A `.sql` file opens as text, which is what
it usually is. To read one as its tables instead, pick the reader by name:

- **File > Open as > SQL dump** for a file that is not open yet, or
- **View > Reopen as > SQL dump** for the one you are already looking at.

Opening a `.sql` that turns out to hold `CREATE TABLE` and `INSERT INTO`
statements says so in the status bar and points at the second of those, so the
reader is one click away rather than something you have to already know about.

`mysqldump`, `pg_dump` and `sqlite3 .dump` output all work. Rather than parse
SQL, Octa scrubs the dialect-only spellings off each statement and replays the
file into a scratch database in memory, then reads that the way it reads a
`.sqlite` file. So a dump with six tables offers the same table picker any
database file does, and the table you pick opens in the current tab if it is
empty and in a new one otherwise, leaving the text you were reading open.

What that handles, because real dumps are full of it: MySQL's conditional
`/*!40101 ... */` comments, `AUTO_INCREMENT`, per-column `COLLATE`,
`CHARACTER SET` and `COMMENT`, `enum(...)` columns, the `KEY` and `UNIQUE KEY`
index clauses, `ENGINE=InnoDB DEFAULT CHARSET=...` table options,
`DEFAULT current_timestamp()`, and backslash escapes inside strings. On the
Postgres side: schema qualifiers (`public.orders` becomes `orders`),
`timestamp with time zone`, the `\restrict` line newer `pg_dump` versions
start with, and **`COPY ... FROM stdin` blocks**, which are how a default
`pg_dump` writes its rows.

Pictures, hashes and other bytes arrive as bytes: MySQL's `_binary '...'` and
the `0x...` of `--hex-blob`, and Postgres' `bytea`. A MySQL `BIT` column is a
number.

**A statement that will not replay is skipped, not fatal.** Every dump is full
of statements no other engine can run (`SET`, `LOCK TABLES`,
`ALTER TABLE ... OWNER TO`), and refusing the file over them would help nobody.
Only failures of statements that carry schema or data are counted, and when
there are any, a dismissible banner says how many and quotes the first, so a
half-imported table is never silent.

Two limits worth knowing:

- **512 MB.** The file is replayed into memory, so a bigger dump is refused
  with a sentence rather than by filling the machine. Load a large dump into a
  real database and connect to that instead.
- **Read-only.** Octa is showing you a snapshot of the dump, not editing it.
  Save as is how you keep a table.

Asking for a reader by name is a menu, so this is the desktop app only: the
command line and the MCP server read a `.sql` as the text it is.

### EPUB

Read-only. Octa converts each chapter's XHTML to Markdown at load
time and renders chapter-by-chapter in the
[EPUB reader view](../usage/view-modes/epub-reader.md). The flat
[Table view](../usage/table-view.md) is still available with one
row per paragraph (`chapter`, `paragraph`, `text` columns), useful
for searching the book's text with the
[filter bar](../usage/search-and-filter.md) or
[SQL](../usage/sql.md).

### GeoJSON

Read-only. Opens by default in the
[Map view](../usage/view-modes/map.md) with OSM (Open Street Map)
tile background.
The [Table view](../usage/table-view.md) is also available with
one row per Feature; the geometry is serialised as **WKT** in a
`__geometry` column, and every property becomes its own column.

### Shapefile

Read-only. A shapefile is a set of sibling files: open the `.shp`
and Octa pulls geometry from it and attributes from the matching
`.dbf` (the `.shx` index is read too). It opens just like GeoJSON,
in the [Map view](../usage/view-modes/map.md), with a `__geometry`
WKT column followed by one column per attribute field. Keep the
companion files next to the `.shp`. Writing is not supported.

### GPX

Read-only. A GPX file holds GPS points from a watch, a phone or a bike
computer. Octa shows one row per point:

| Column       | Holds                                               |
|--------------|-----------------------------------------------------|
| `kind`       | `waypoint`, `track` or `route`                      |
| `track`      | The name of the track or route the point belongs to |
| `segment`    | The track segment, counted from 1 (tracks only)     |
| `name`       | The point's own name, when it has one               |
| `lat`, `lon` | The position in degrees                             |
| `elevation`  | Metres above sea level                              |
| `time`       | When the point was recorded, in UTC                 |

It opens in the Table view, and the
[Map view](../usage/view-modes/map.md) plots the points, since the table
has `lat` and `lon` columns. A track is drawn as its points, not as a line.
Extensions such as heart rate or cadence are not read.

### KML and KMZ

Read-only. KML is the format of Google Earth and Google My Maps; a `.kmz`
is the same file zipped, and Octa reads the `doc.kml` inside it (or the
first `.kml` it finds). One row per Placemark:

| Column        | Holds                                                    |
|---------------|----------------------------------------------------------|
| `name`        | The placemark's name                                     |
| `description` | Its description, as written (it may contain HTML)        |
| `folder`      | The folders it sits in, joined with ` / `                |
| `kind`        | `Point`, `LineString`, `Polygon` or `MultiGeometry`      |
| `lat`, `lon`  | The position of its first point, in degrees              |
| `altitude`    | The altitude of its first point, when the file gives one |

It opens in the [Map view](../usage/view-modes/map.md), where lines and
polygons are drawn whole, holes included. A placemark without a place keeps
its row, with empty coordinates. Styles, `gx:Track` and network links are
not read. A `.kmz` is unpacked up to the decompression limit in Settings.

### Delta Lake and Apache Iceberg

Read-only, and what you open is a **directory**, not a single file:
a Delta or Iceberg table is a folder of Parquet data files plus a
transaction log (`_delta_log/`) or metadata layer (`metadata/`) that
records which files form the current snapshot. Use
**File -> Open table folder...** and pick the table directory; Octa
detects whether it is Delta or Iceberg and reads the current
snapshot through DuckDB's `delta_scan` / `iceberg_scan`.

Two things to know:

- The DuckDB `delta` / `iceberg` **extensions install on first use,
  which needs network access**. After that they are cached and work
  offline.
- The directory must be **complete**: the log/metadata plus every
  Parquet file it references. A single `.parquet` lifted out of such
  a table is just a fragment, open it with the
  [Parquet reader](#streaming-readers-large-files-ok) instead.

### Lance

Read and written. A Lance dataset is a **directory** holding `_versions/` and
`data/`, usually named `something.lance`, and it is often used for machine
learning data with vector columns.

- **To open one**, use **File -> Open table folder...**, or right-click the
  folder in the sidebar and pick **Open as dataset...**. On the command line
  and in MCP tools, pass the folder as you would a file:
  `octa --head vectors.lance`.
- **To create one**, use **File -> Save As...** with a name ending in `.lance`,
  or `octa --convert data.csv vectors.lance`.

What to know:

- **The first use downloads DuckDB's `lance` extension**, about 100 MB, which
  takes about 300 MB on disk. After that it is cached and works offline. Octa
  reads and saves these datasets in the background, so the window stays usable
  meanwhile. The extension exists for Linux, Windows on x86-64 and macOS on
  Apple silicon.
- **Every save adds a new version** holding the whole table. The version before
  stays in the folder, so a save that fails changes nothing, but the folder grows
  with each save. This is why auto-save skips Lance tabs. Octa cannot list these
  versions yet, and it rebuilds no index built on the dataset.
- **Column types are kept**, including vectors, lists and structs. These show as
  text such as `[0.5, 1.5]`, which you can edit. A value that no longer fits its
  column stops the save with an error, and the dataset stays as it was.
- **Durations are written as text**, because Lance cannot store DuckDB's interval
  type. Lance also refuses a column name holding a dot.
- **Octa will not write over** a plain file or a folder holding other files.
- **A dataset is a folder, not a file**, so it cannot go into an encrypted zip, be
  uploaded to cloud storage in one piece, go to stdout or be split by a size limit.
  A single `.lance` file inside `data/` is one fragment, not a table: opening
  one in the app opens the dataset it belongs to, and the command line asks for
  the folder.

### Archives (zip / tar / tgz)

Read-only. The archive opens as a table listing one row per entry
(`path`, `size_bytes`, `compressed_bytes`, `mtime`, `is_dir`,
`type`). An action bar above the table extracts the selected entry
into a tempfile and opens it as a fresh tab, so any reader Octa
supports works on archive contents. See the
[Archive Viewer](../usage/archive-viewer.md) page for the full
walkthrough.

### Mail, calendars and contacts

Each file becomes one table per kind of item it holds (Mail, Calendar,
Contacts, Tasks, Notes) plus an Attachments table whose `content` cells hold
the files. Bodies are plain text (an RTF-only Outlook body stays empty),
times are shown as written, recurring events stay one row with their rule as
text. `.ost`/`.nst` offline caches, `.pab` and `.nk2` are not read. See
[Mail, calendar and contact files](../usage/mail-and-calendar-files.md).

### Fixed-width (FWF)

Reading is best-effort. Fixed-width files have no delimiter: each
field sits in a fixed range of character columns, padded with
spaces. Octa infers the column boundaries by sampling the leading
lines and finding the character positions that are blank in every
line (the gaps between fields), and treats the first line as the
header (blank header cells become `col_1`, `col_2`, ...). In a short
file a space inside a value or a name can line up on every line and
look like a gap, so two stretches one space apart stay one column when
no name sits over the second (`2024-01-05 10:00`, `Zürich Łódź`) or no
value sits under one of them while the name's words touch the space
(`Unit price`). An entirely empty column one space from its neighbour
is joined to it the same way, as the file cannot tell the two apart.
Values are typed like a CSV's: whole numbers, decimals, ISO dates and
true/false. Detection works best on cleanly aligned
exports (typical mainframe / spreadsheet `.prn` output); a column
whose values run together with its neighbour cannot be split.
Claims `.fwf` and `.prn` only (not `.txt`, which stays plain text).

Writing pads every value to its column's width. By default each column
is as wide as its longest value or name, numbers at the right edge, with
one space between columns and the names on the first line, so the file
reads back as it was. **Save as** to a `.fwf` or `.prn` lets you set every
width, the side each column sits on, zero filling and both switches, with a
preview; see [Saving a fixed-width file](../usage/saving.md#saving-a-fixed-width-file).
A value longer than its column stops the save unless you cut it to fit.

### Source code and config files

Octa opens common source-code and configuration files as plain text
(one row per line) and syntax-highlights them in the
[Raw view](../usage/view-modes/overview.md). Because they are
registered formats, they appear in the open dialog's **All Supported**
filter rather than only opening via the catch-all fallback. Recognised
extensions include:

- **Python** `.py`, `.pyw`, `.pyi`
- **Rust** `.rs`
- **Shell** `.sh`, `.bash`, `.zsh`, `.fish`, `.bat`, `.ps1`
- **C / C++** `.c`, `.cpp`, `.cc`, `.cxx`, `.h`, `.hpp`, `.hxx`
- **Go** `.go`
- **JS / TS / Web** `.js`, `.jsx`, `.mjs`, `.cjs`, `.ts`, `.tsx`,
  `.html`, `.htm`, `.css`, `.scss`, `.sass`
- **JVM** `.java`, `.kt`, `.kts`, `.scala`, `.groovy`
- **Scripting** `.rb`, `.php`, `.pl`, `.lua`, `.swift`
- **Data science** `.r`, `.jl`
- **Terraform / HCL** `.tf`, `.tfvars`, `.hcl`
- **Container files** `Dockerfile`, `Dockerfile.*` (e.g. `Dockerfile.dev`),
  `Containerfile`, `Containerfile.*` - these have no extension but Octa
  recognises them by name, opens them with syntax highlighting, and shows them
  in the sidebar file browser.
- **Misc** `.tex`, `.dart`, `.ex`, `.exs`, and the plain-text /
  config set (`.txt`, `.ini`, `.cfg`, `.conf`, `.properties`, `.env`,
  `.editorconfig`, `.gitignore`, `.dockerignore`). A `.log` that is not a log in a known format opens as plain text too; see
  [Log files](../usage/log-files.md).

Any other unknown extension still opens through the plain-text reader,
so you can always open *something*.

### Text file encodings

Text, source-code, Markdown, JSON, JSON Lines, YAML, TOML, XML, HTML,
Jupyter, GeoJSON, vCard and iCalendar files do not have to be UTF-8. Octa detects the
encoding automatically: it honours a byte order mark (BOM), recognises
UTF-16 without one by its zero bytes, takes the UTF-8 fast path when the
bytes are valid UTF-8, reads an XML or HTML file in the character set its
`<?xml ... encoding="...">` or `<meta charset="...">` names, and otherwise
falls back to character-set detection. Files saved as **Windows-1252 /
Latin-1** or **UTF-16** (common on non-English Windows, from Excel's
"Unicode text" export, and from Windows PowerShell, which writes UTF-16 by
default) open correctly instead of failing or showing garbled characters.
The detected text is decoded to UTF-8 in memory; your file on disk is
untouched. JSON, JSON Lines, YAML, TOML, Markdown, Jupyter and GeoJSON
files are saved as UTF-8, and so is a table saved as XML or HTML. XML or
HTML edited in the Raw view is saved in the character set
its declaration names, so the declaration stays true; a letter that set
cannot store stops the save, see
[Characters that do not fit](../usage/saving.md#characters-that-do-not-fit).
**UTF-32** is not read: such a file is refused by name, so save it as
UTF-8 or UTF-16 first.

The files you write by hand for Octa are read the same way: a JSON
Schema for `--validate-schema`, a rules file, a recipe and an anonymise
spec. So one saved by Notepad with a byte order mark, or redirected
from Windows PowerShell (`octa --export-schema ... > schema.json`
writes UTF-16 there), works like a UTF-8 one. An e-invoice (XRechnung,
ZUGFeRD) is read in the character set its declaration names, and the
HTML body of an Outlook `.msg` in the item's own code page.

**DBF** files, and the attributes of a shapefile, name their character
set in their header: the Windows code pages, the DOS ones dBase and
Clipper wrote (437, 850, 852 and others) and the East Asian ones are
all read. A `.cpg` file beside it (the shapefile convention) wins over
the header. A header that names none, or only "the system's ANSI page",
is told from the records: valid UTF-8 is UTF-8, anything else is
guessed as described below. Octa writes DBF files in UTF-8 and says so
in the header.

CSV, TSV and fixed-width files are detected the same way. A CSV or TSV
in another character set is first copied into a temporary UTF-8 file,
which then streams in like any CSV: the first rows at once, the rest in
batches as you scroll. Fixed-width and text files are decoded in memory,
as they are read whole anyway. A UTF-8 file with a few damaged bytes
opens as UTF-8, those bytes shown as the replacement character (a
question mark in a diamond), and a banner says so. That holds for every text
format, see [Damaged files](../usage/damaged-files.md).

When the guess is wrong, **View > Reopen as > Character set** reads the
file again in the one you pick: UTF-8, UTF-16, Western European
(Windows-1252 or ISO-8859-15), Central European (Windows-1250), Cyrillic
(Windows-1251), Greek (Windows-1253), Turkish (Windows-1254), Baltic
(Windows-1257), Japanese (Shift_JIS), Chinese simplified (GB18030),
Chinese traditional (Big5) or Korean (EUC-KR). The entries are greyed
for formats other than CSV, TSV, fixed-width and text. The Raw view
shows the file in the same character set.

DuckDB reads files in place in UTF-8 only, so wherever it does, a CSV,
TSV or JSON Lines file in another character set is first copied into a
temporary UTF-8 file: in [large-file mode](../usage/large-files.md), for
the parts of a folder opened as one table, for a file or folder
[library](../usage/sql.md) in the SQL panel, for `--sql --stream`, and
for the MCP tools on a large file. Only the first megabyte decides the
character set there. A packed part (`.csv.gz`) is handed to DuckDB as it
is, so it has to be UTF-8.

A file in an older character set does not say which one it is (an XML
or HTML file that declares it is the exception), so Octa
guesses from its bytes. ISO-8859-15 cannot be told from its neighbours
(its euro sign reads as `¤`), and a short Baltic file can read as Central
European: open those through **Reopen as**. A SQL query that names such
a file itself, in `read_csv(...)`, reads it through DuckDB, which needs
the set named:
`read_csv('file.csv', encoding = 'utf-16')`. For sets other than UTF-8,
UTF-16 and Latin-1, DuckDB downloads its encodings extension (about
290 MB) the first time.

## Regional conventions in delimited files

Files written on a German, French or Scandinavian machine differ from
the Anglo-American default in three ways, all handled without a setting:

- **Semicolon separators.** The delimiter is detected from the first
  lines of the file (`,`, `;`, `|` and tab are all recognised), so a
  `;`-separated export opens correctly. A character counts as the
  separator only when it splits most of those lines into the same number
  of parts, so a one-column list where a few values hold a `|` stays one
  column, and a `;` file whose header names `x,y` stays a `;` file.
- **Rows with more values than the header.** As in Excel and LibreOffice,
  nothing is dropped: the extra values go into columns added after the
  file's own (`column_3`, `column_4`, ...), and a banner over the table says
  how many rows held more and names the added columns. The command line
  prints the same as a `note:`, and the MCP tools return it as `layout_note`.
  A separator at the end of every line adds no column.
- **European numbers.** `1.234,56` and `3,14` are read as numbers rather
  than text, decided per column. Undecidable columns such as a whole
  column of `1,234` raise a small dialog instead of being guessed at.
  See [European number formats](../usage/editing.md#european-number-formats).
- **Dotted dates.** `31.12.2024` is a recognised date layout; see
  [Date Inference](../reference/date-inference.md).

## Wrong or missing file extensions

Octa does not rely on the extension alone. When a file's extension is
missing, wrong, or unrecognised, it looks at the **content** to pick a
reader:

- **Magic bytes** identify binary formats regardless of name, a
  Parquet file called `export.bin`, a SQLite database with no
  extension, a ZIP-based archive, and so on.
- **Structure probes** recognise text formats: a `.txt` that is
  actually JSON, or a delimited file whose extension doesn't match.

This works in two places. When opening a file, Octa consults the
content sniffer before falling back to plain text. And if the reader
chosen from the extension *errors* (for example a `.csv` that is really
Parquet), Octa retries with the sniffed reader instead of just showing
a parse error. The upshot: renamed and mislabelled files usually just
open as the right thing.

## Repairing malformed CSV / TSV files

CSV and TSV files in the wild are often slightly broken: control
characters, a delimiter that disagrees with the extension (a `.csv` that
is really tab-separated), or ragged rows with uneven column counts. Octa
can offer to clean these up on open. A UTF-8 byte order mark at the start
is not one of them: spreadsheet programs want it, Octa writes it on
request, and it is read without a prompt. Nor is a character set other
than UTF-8 (see [Text file encodings](#text-file-encodings)): the file is
read in it, with or without a repair.

This is **off by default**. Turn on **Offer repair on malformed files**
in [**Settings → Opening files**](../reference/settings.md#opening-files).
With it on, when a CSV/TSV reads but looks malformed, a prompt appears
that lists what was detected and shows a preview of the repaired result.
You choose:

- **Repair and open** re-detects the delimiter and strips stray markers.
- **Open without repair** loads the file as-is.
- **Cancel** backs out.

Rows of uneven length are no reason for a repair: every read keeps a longer
row's extra values in added columns and pads a shorter row with empty cells
(see **Rows with more values than the header** above).

The repair only changes what Octa loads into memory, **your file on
disk is never modified**. It applies to CSV/TSV only. See
[CSV quote / escape](../reference/csv-quote-escape.md) for the related
quoting and delimiter rules.

## Multi-table files

SQLite, DuckDB, GeoPackage and Microsoft Access can hold multiple tables,
and so can a SAS transport file with several datasets. When you
open such a file, Octa shows a **table picker** dialog listing the
available tables with row counts and schemas, so you can pick one
to load, or tick several to open each in its own tab. Single-table
databases auto-load without the picker. From
the MCP or CLI side, [`list_tables`](../mcp/tools/list_tables.md)
lists the tables, and every result-bearing MCP tool
accepts a `table` argument to pick one.

The picker lists the **views** of a SQLite, DuckDB or GeoPackage file too,
after its tables and marked with a dimmed **view**. A view opens read-only.
`list_tables` leaves views out, but a view's name works as the `table`
argument and as `--table` on the command line.

### Excel multi-sheet workbooks

Excel workbooks behave differently from databases: Octa treats each
worksheet as a table and opens several at once, each in its
own tab.

- If the workbook has up to N sheets, all of them open
  automatically. `N` is the Excel sheets to auto-open (default 5),
  can be changed in
  [**Settings → Performance**](../reference/settings.md#performance).
- If it has more than N, a sheet picker appears listing every
  sheet with the first `N` pre-checked. Tick the ones you want
  (**Select all** / **Select none** help) and click **Open**. You
  can pick any number of sheets, including all of them.

The first row of each sheet is used as the header row, the same as the
single-sheet behaviour.

Excel stores every number as a floating-point number. A column opens as
whole numbers when every value in it is whole, else as decimals, so a column
of 1, 2, 3 shows `1`, `2`, `3` and not `1.0`. An error cell opens as the text
Excel shows, such as `#DIV/0!` or `#N/A`. ODS files are read the same way.

A sheet opens as Excel shows it: rows and columns Excel hides stay hidden,
a merged cell's value repeats in every cell it covers, and hidden sheets
open with a mark on their tab. See
[Hidden rows and merged cells](../usage/hidden-and-merged-cells.md).

Every tab is labelled `workbook.xlsx - Sheet name`, so three sheets of one
file are three tabs you can tell apart rather than three tabs called
`workbook.xlsx`. The same goes for a table you pick out of a SQLite or DuckDB
file. Renaming the tab (right-click it) still overrides the label.

Saving one sheet's tab leaves the other sheets as they are, see
[Saving](../usage/saving.md#excel-xlsx-xlsm).

## Compressed files

Gzip (`.gz`) and Zstandard (`.zst`) inputs decompress transparently:
`data.csv.gz` opens as a normal CSV, in the GUI, the CLI, and the MCP
tools alike. The inner format comes from the middle extension. Saving a
compressed file recompresses it back with the same codec. A
decompression size cap (Settings > Performance > Decompression size cap,
default 4 GB, or `--max-decompressed` on the command line) guards against
decompression bombs.

## Datasets (folder of parts)

A directory can be a table too. **File > Open table folder...** (or
right-click a directory in the folder sidebar and pick **Open as
dataset...**) opens:

- **Delta Lake** directories (marked by `_delta_log/`), **Apache
  Iceberg** directories (marked by `metadata/`) and **Lance** datasets
  (marked by `_versions/`), read through DuckDB's extensions (installed
  over the network on first use, then cached).
- Any other directory holding data parts: Parquet, CSV/TSV, or JSON
  Lines files (scanned up to 8 levels deep). The majority family is
  read as one table and a banner lists any skipped files.

## Format conversion

The CLI's [`octa --convert IN OUT`](../cli/convert.md) routes through
the same readers / writers as the GUI, so any read+write pair is a
valid conversion target:

```bash
octa --convert data.csv data.parquet
octa --convert legacy.xlsx tidy.sqlite
octa --convert measurements.dta measurements.json
```

Read-only formats (SAS, Microsoft Access, QVD, RDS, HDF5, MATLAB, NetCDF, NumPy, MessagePack, BSON,
EPUB, PDF, Word, Writer, GeoJSON, Shapefile, GPX, KML, Delta Lake, Iceberg, archives) are rejected up-front as conversion targets, so Octa surfaces a
clear error rather than silently writing a malformed file.

## See also

- [`octa --convert`](../cli/convert.md), the CLI for round-tripping
  between any two writable formats.
- [View modes overview](../usage/view-modes/overview.md) covers
  which view Octa picks for each format.
- [Saving files](../usage/saving.md) covers read-only formats and
  diff-based DB writes.
- [Date inference](../reference/date-inference.md) explains how
  string columns in text formats get promoted to typed dates on
  load.
