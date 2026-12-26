//! Getting around: opening files, moving in the grid, editing, saving,
//! sorting, tabs and the shortcut list.
//!
//! One of six topic files split out of `content.rs`, which held all 77 section
//! bodies in a single 4,261-line, 192 KB file. Text moved verbatim; the parent
//! `content/mod.rs` re-exports every constant, so `documentation::sections()`
//! is untouched.
//!
//! ASCII only: egui's bundled font renders typographic punctuation as tofu.

pub const GETTING_STARTED: &str = r#"# Getting Started

> **Full documentation online:** <https://thorstenfoltz.github.io/octa/>
>
> This dialog is the short version, always matching the build you are
> running. The site carries the same material plus screenshots, the CLI
> reference, the MCP tool pages and the settings reference.

Open a file from **File > Open** (or **Ctrl+O**), pick one or more from the
**File > Recent files** submenu, or pass paths on the command line:

```
octa path/to/file.parquet other.csv
```

Multiple files open into separate tabs.

In **File > Recent files** the cross at the right of an entry takes it off the
list, and **Clear list** at the bottom empties it. The files themselves are not
touched.

## Other programs some features use

Opening, editing, querying and saving need nothing else. A few features
run a program you install yourself, found on your PATH:

- `git`: comparing with an earlier commit, Cell History, Git marks in the
  folder sidebar
- `aws`, `az`, `gcloud`: cloud storage sign-in and bucket lists, IAM and
  Entra ID database sign-in
- `ollama`: the assistant on a local model
- `claude`, `copilot`, `codex`: the assistant on a plan you already pay for

Install the ones you need first. **Other Programs Octa Works With** has the
install commands and what to do when one is not found.

## Greyed menu entries

A menu entry that does not apply right now stays in its place, greyed. Hover it
and the tooltip says why, for example that a table has to be open first. To run
any command by name, press **Ctrl+K** (see **Find a Command**).

## A toolbar too wide for the window

On a small screen the toolbar holds more than fits. It scrolls sideways: point
at it and use the mouse wheel, or drag the slim scrollbar under the row. The
window buttons on the right (with a custom title bar) keep their place and are
never pushed off the edge.

Drag-and-drop from the OS file manager is **not** wired up. On Linux
Wayland sessions winit does not deliver drop events, and Octa does not
subscribe to them on the other platforms either. Use **File > Open**
to open files.

## Read + write formats

- Tabular columnar / data-science: Parquet, Avro, Arrow IPC, ORC
- Plain text / interchange: CSV, TSV, fixed width (`.fwf`, `.prn`), JSON,
  JSONL, XML, TOML, YAML
- Office: Excel (`.xlsx`), OpenDocument Spreadsheet (`.ods`)
- Databases (diff-on-save row edits, no schema changes): SQLite (`.sqlite`,
  `.sqlite3`, `.db`), DuckDB (`.duckdb`, `.ddb`), GeoPackage (`.gpkg`)
- Statistical: SPSS (`.sav`, `.zsav`), Stata (`.dta`), SAS transport
  (`.xpt`, `.xport`). A transport file is written as version 5, the one
  regulators ask for, when column names have at most 8 characters and
  text at most 200 bytes, else as version 8. A column name must be a SAS
  name (letters, digits and `_`, not starting with a digit), any other
  is refused by name. A file of several datasets is not overwritten.
- Other: dBase / DBF, Jupyter notebooks (`.ipynb`), Markdown (`.md`),
  Plain Text
- Source / config text with syntax highlighting (`.py`, `.rs`, `.go`, web
  markup, ...). Extension-less container files (`Dockerfile`, `Dockerfile.*`,
  `Containerfile`, `Containerfile.*`) are recognised by name, highlighted, and
  listed in the sidebar file browser.

### What a save keeps

Writing a format is not the same as reproducing the file you opened.
Octa works on a flat table of typed cells, and what a format carries
beyond that survives only where reader and writer were built as a pair:

- Excel keeps cell formatting and formulas (both opt-in under
  **Settings > Saving files > Write options**), notebooks keep their cell
  outputs, Markdown / source / plain text are written back line for
  line (a table of several columns saved as text becomes one row per line,
  its values separated by tabs, under a line of the column names, and saved
  as Markdown a Markdown table, as is a one-column table from any other file,
  so its name is kept), and
  SQLite / DuckDB / GeoPackage are edited in place so
  untouched tables, views and indexes stay as they were.
- A CSV or TSV column holding any text, or numbers beside dates or `TRUE`,
  is a text column, and every value in it stays as written: `TRUE`, `1.50`
  and `1e3` stay that, so such a file opened and saved is the file you
  started with. Numbers there sort as text and do not add up: change the
  column's type to a number to calculate with it.
- A date and time written with a zone (`Z`, `UTC`, `+01:00`) is stored as
  its moment in UTC when you save it to Parquet or Arrow IPC. A column
  converted from such text keeps its zone there: the file holds the right
  moment and names the zone.
- JSON, JSONL, XML, TOML and YAML are nested documents, and a table is
  not nested. Reading flattens nested objects into dotted column names
  (`address.city`); saving from the Table view writes a flat array of
  records, or for XML a generic `<data><row>` document. To keep the
  structure, edit in the Raw view, which saves your text exactly as it
  stands, or, for JSON and YAML, in the tree view, which keeps the nesting
  and rewrites only the layout.
- Numbers in YAML and TOML are floating point by those formats' own rules:
  past about 15 digits they round on reading; such a number Octa saves is
  written as quoted text so no digit is lost. Quote it in the file to keep it
  exact. See **Exact Numbers**.
- YAML text that older YAML readers (YAML 1.1, such as Python's PyYAML) would
  read as another type, such as `no`, `NO`, `12:30` or `1_000`, is written in
  quotes, cell or column name, so it stays text there too. Date columns stay
  unquoted, so those readers get dates. An edit in the YAML tree keeps each
  text quoted or bare as the file had it, so Ansible's `become: yes` stays
  bare.
- Lists, structs and maps in Parquet, Arrow IPC, ORC and Avro show as text,
  and a save writes them as text.
- Binary cells stay bytes in Parquet, Arrow IPC, Avro, ORC, SQLite and
  DuckDB. Every other format writes them as the hex the table shows
  (`00 ff 0a`), and dBASE refuses them.
- Dates, and dates with times, keep their type in Parquet, Arrow IPC, DuckDB,
  Excel, ODS, Avro, ORC and Stata (to the millisecond). A Stata file's date
  columns open as dates; weeks, months, quarters and years stay numbers. A
  column holding a value that does not read as a date is written as text, so
  nothing is lost. An Avro `timestamp` written by
  another program is a moment and opens on the UTC clock.
- Parquet, Arrow and ORC have one type per column. A value of another kind,
  such as `n/a` in a column of numbers, would be empty in the file, so Octa
  asks before it saves. See **Values that do not fit their column** under
  Saving.
- An empty cell in TOML leaves its key out of that row (TOML has no empty
  value), so a number column with gaps reads back as numbers; a column empty
  in every row does not come back. XML keeps the spaces at the start and end
  of a value, not the line breaks round a value on lines of its own. A line
  break inside a value or column name of a fixed-width file is written as a
  space, or it would move every line after it.
- SPSS, Stata and dBASE write a number column as text when a value in it would
  be rounded or dropped. A text longer than a cell can hold (254 bytes in
  dBASE, 2,045 in Stata, 32,767 in SPSS) stops the save and names the column.
- Avro, XML, dBASE and SAS transport do not allow every column name (no
  spaces, for one), and they, JSON, YAML, TOML and SPSS cannot hold two columns
  of the same name. Octa does not rename a column for you: the save stops and
  names it.
- A notebook holds cells, so only a table with the columns `Type` and
  `Source` can be saved as `.ipynb`.
- A save writes the new file beside the old one and swaps them once it is
  complete, so a save that fails leaves the old file as it was. When it cannot
  reach a cloud object or a packed `.gz`, the tab stays unsaved.
- Excel always writes `.xlsx` structure whatever extension it read, and
  SPSS variable / value labels are not carried into a `.sav` Octa writes.

## Read-only formats

- SAS (`.sas7bdat`)
- Microsoft Access (`.mdb`, `.accdb`), Access 97 to 2019, no driver
  needed: the table picker lists the tables, without system and hidden
  ones. Currency and Decimal keep every digit, a Date/Time column
  without times opens as dates. Attachments open empty. A database with
  a password asks for it (the command line and the MCP server read it
  from the environment variable `OCTA_ACCESS_PASSWORD`).
- Reading SAS transport (`.xpt`, `.xport`), versions 5 and 8: SAS date
  and time formats open typed, missing numbers are empty, and a file
  with several datasets offers them in the table picker. Variable labels
  are not read. (The format can be saved, see above.)
- QlikView data (`.qvd`): dates and times open typed. A number Qlik shows
  as a different text (`007`) opens as that text.
- R Datasets (`.rds`, `.rdata`, `.rda`)
- HDF5 (`.h5`, `.hdf5`, `.hdf`): every dataset is a table named by its
  path (`/sensors/temperature`), at any depth; several go through the table
  picker, one opens directly. An array opens with one row per entry of its
  first dimension, further dimensions as columns. pandas' default `to_hdf`
  stores one frame as several datasets, which show as separate tables.
- MATLAB (`.mat`, versions 5 and 7.3): every variable is a table in the
  table picker. A vector is one column, a matrix columns `c1`, `c2`, ...,
  a struct of equally long fields one column per field. Whole numbers open
  as whole numbers, `NaN` as an empty cell. MATLAB tables, strings,
  sparse and complex matrices are listed but do not open, and say why.
- NetCDF v3 (`.nc`)
- NumPy (`.npy`, `.npz`)
- MessagePack (`.msgpack`, `.mpk`)
- BSON (`.bson`)
- EPUB (`.epub`)
- HTML (`.html`, `.htm`): every `<table>` on the page opens as its own
  table, the way workbook sheets do; a `<caption>` names it. `rowspan` and
  `colspan` expand into repeated cells, and a leading row of `<th>` becomes
  the header. **File > Open URL** fetches a page and hands it straight
  here, so a Wikipedia article opens as its tables. To read the markup
  itself, use **View > Reopen as > Text**.
- SQL dump (`.sql`, opt-in): a `.sql` opens as text, as it should. To read a
  `mysqldump`, `pg_dump` or `sqlite3 .dump` as its tables, ask for it by name
  with **File > Open as > SQL dump** or **View > Reopen as > SQL dump**;
  opening a `.sql` that turns out to hold CREATE TABLE and INSERT INTO says so
  in the status bar and points at that entry. Octa
  scrubs the dialect off each statement and replays the file into a scratch
  database, then offers the same table picker a database file does. Statements
  no engine but the original could run are skipped quietly; when one carrying
  schema or data fails, a banner says how many and quotes the first. Capped at
  512 MB, since the replay happens in memory.
- GeoJSON (`.geojson`)
- Shapefile (`.shp`)
- GPX (`.gpx`): one row per waypoint, track point or route point
- E-invoices: XRechnung (`.xml`), ZUGFeRD 2 and Factur-X (`.pdf`), as the
  Invoice and Invoice lines tables. See **E-invoices**.
- KML and KMZ (`.kml`, `.kmz`): one row per placemark
- Delta Lake / Apache Iceberg (table directory; **File -> Open table folder...**)
- Lance (dataset directory, read and written; see **Datasets**)
- Mail, calendars and contacts (`.eml`, `.mbox`, `.msg`, `.oft`, `.pst`, `.olm`,
  `.ics`, `.vcs`, `.vcf`). See **Mail, Calendar and Contacts**.

When saving, the original format and settings (e.g. CSV delimiter) are
preserved. Database writes only update changed rows and reject schema
changes; rename or add columns in another tool first.

## Multi-sheet Excel

Each worksheet of an Excel workbook is treated as a table. Workbooks
with up to N sheets (default 5, **Settings > Opening files > Excel sheets
to auto-open**) open all sheets at once, each in its own tab. With more
than N sheets, a picker lets you choose which to open (you can pick more
than N, or all).

Excel stores every number as a floating-point number. A column opens as
whole numbers when every value in it is whole, else as decimals, so a column
of 1, 2, 3 shows `1`, `2`, `3` and not `1.0`. An error cell opens as the text
Excel shows, such as `#DIV/0!` or `#N/A`. ODS files are read the same way.

Each tab is labelled `workbook.xlsx - Sheet name` so sheets of one file can be
told apart; a table picked out of a SQLite or DuckDB file is labelled the same
way. Renaming the tab still overrides the label.

**Several tables on one sheet.** When a sheet holds two or more tables,
side by side or one under another with empty rows or columns between them,
a banner offers **Open as N tables**: each opens in a tab of its own
(`Report, table 1`, ...), named by its own header row, and the sheet's tab
closes unless you changed it. A table is at least two rows whose first row
is all text; a title or a note on its own is no table, and rows cut off by
an empty row join the table above them. **Dismiss** keeps the sheet whole.
The command line (`--describe --table`) and the MCP tools take the same
names.

**Hidden rows and merged cells.** A sheet opens as Excel shows it. Rows
and columns Excel hides stay hidden: the status bar's **Hidden rows** chip
or **Edit > Show hidden rows**, and **Columns > Show hidden columns**,
bring them back (when Excel hides every column, all of them show). A merged cell that covers
more than one row repeats its value in every cell it covers below the
header row, so a region merged over three rows reads as that region in
each of them. A merge on a single row (a title, a subtitle or a section
band) is left alone, as it belongs to no row's data. A merge in the
header row is left alone too, so no column is renamed. Hidden sheets open as
tabs too, and hovering one says **Hidden in Excel** or **Very hidden in
Excel**. A banner says what Excel hides until nothing is hidden any more
or you click **Dismiss**. **Save** writes your changes into the workbook
and keeps its hidden rows, hidden columns and merges as they were. The
repeated merge values are never written back. `.xls` and `.xlsb` files
give merges and hidden sheets only. The command line and the MCP tools
read every row, hidden or not, and say what Excel hides in a note.

## Excel formulas

A cell computed by a formula shows the value Excel last calculated, and the
formula behind it comes along: **hover the cell** to see it, or open the
**Record** view (F4), which lists it beside the field.

**Save** writes your changes into the workbook and leaves its formulas alone.
A new file (**Save as**) holds values, not formulas. Turn on **Settings >
Saving files > Write options > Excel > Keep Excel formulas when saving** to
write them there too. It is off by default for a reason worth knowing: Excel
recalculates a formula when it opens the file, so the number in the saved
workbook can end up different from the one Octa showed you.

Two things retract a formula in a new file, whatever the setting says, because keeping them
would put a wrong answer in the file:

- **A cell you edited.** Your value is what you meant; a formula that would
  recompute over it is no longer true.
- **A table whose rows or columns you moved, added or deleted.** A formula says
  `=B2*C2`, and inserting a row changes what `B2` points at. Octa cannot
  rewrite the references, so it drops every formula rather than keep ones that
  now mean something else.

## How the separator is found

A CSV file can be separated by `,`, `;`, `|` or a tab. Octa reads the first
lines and takes the character that splits most of them into the same number of
parts, so a `;` export from a German or French spreadsheet opens as columns. A
title line above the table does not count against it. A character on only a
few lines is no separator: a one-column list where a few values hold a `|`
stays one column. A TSV file is always split at tabs.

A row with more values than the header has names loses none of them. As in
Excel and LibreOffice, the extra values go into columns added after the
file's own (`column_3`, `column_4`, ...), and a banner over the table says how
many rows held more and names those columns. A separator at the end of every
line adds no column.

## Repairing a malformed CSV / TSV

Turn on **Settings > Opening files > Offer repair on malformed files** and,
when a CSV/TSV reads but looks malformed (stray control characters, or a
delimiter that disagrees with the extension), Octa offers to clean it up on
open. Rows of uneven length are no defect, see above. A UTF-8 byte order mark at
the start is fine and never asks for a repair, and neither is a character
set other than UTF-8: the file is read in it either way. It lists
what it found, shows a preview, and lets you **Repair and open**, **Open
without repair**, or **Cancel**. The file on disk is never changed.

## Character sets

CSV, TSV, fixed-width, text, Markdown, JSON, YAML, TOML, XML, HTML, notebook,
GeoJSON, vCard and calendar files do not have to be UTF-8. Octa finds the character set a file
was written in (a German Excel CSV is often Windows-1252, Excel's "Unicode
text" and Windows PowerShell's output are UTF-16, with or without the marker
at the start) and shows its letters correctly, in the table and in the Raw
view. An XML or HTML file that names its character set is read in that one.
A UTF-8 file with a few damaged bytes opens as UTF-8, with only those bytes
shown as a question mark in a diamond, and a banner says so. UTF-32 is not read: save such a file
as UTF-8 or UTF-16 first. JSON, YAML, TOML, Markdown, notebook and GeoJSON
files are saved as UTF-8, and so is a table saved as XML or HTML. XML or HTML
edited in the Raw view is saved in the character
set its declaration names, so the declaration stays true; a letter that set
cannot store stops the save like any other.

The files you write by hand for Octa (a JSON Schema for `--validate-schema`, a
rules file, a recipe, an anonymise spec) are read the same way, so one saved by
Notepad with a byte order mark, or redirected from Windows PowerShell (UTF-16),
works. An e-invoice is read in the character set its declaration names, and
the HTML body of an Outlook `.msg` in the item's own code page.

DBF files, and the attributes of a shapefile, name their character set in
their header: Windows, DOS (437, 850, 852 and others) and East Asian code pages
are all read. A `.cpg` file beside it (the shapefile convention) wins over the
header. A header that names none is told from the records: valid UTF-8 is
UTF-8, anything else is guessed. Octa writes DBF files in UTF-8.

When the letters still look wrong, **View > Reopen as > Character set** reads
the file again in the one you pick: UTF-8, UTF-16, Western European
(Windows-1252 or ISO-8859-15), Central European, Cyrillic, Greek, Turkish,
Baltic, Japanese (Shift_JIS), Chinese simplified (GB18030), Chinese
traditional (Big5) or Korean (EUC-KR). The entries are greyed for other
formats. The file on disk is never changed by opening it.

DuckDB reads files in place in UTF-8 only, so wherever it does, a CSV, TSV or
JSON Lines file in another character set is first copied into a temporary
UTF-8 file: in large-file mode, for the parts of a folder opened as one table,
for a file or folder library in the SQL panel, for `--sql --stream` and for the
MCP tools on a large file. Only the first megabyte decides the character set
there. A packed part (`.csv.gz`) is handed to DuckDB as it is, so it has to be
UTF-8.

A file in an older character set does not say which one it is (unless it
is an XML or HTML file that declares it), so Octa
guesses from its bytes. ISO-8859-15 cannot be told from its neighbours (its
euro sign reads as another sign), and a short Baltic file can read as Central
European: open those through **Reopen as**. A SQL query that names such a file
itself, in `read_csv(...)`, reads it through DuckDB, which needs the set named:
`read_csv('file.csv', encoding = 'utf-16')`. For sets other than UTF-8,
UTF-16 and Latin-1, DuckDB downloads its encodings extension (about 290 MB)
the first time.

Saving keeps the character set: a plain **Save** writes the file back in its
own, and **Save as** to a CSV, TSV, text or fixed-width file asks, starting
at the file's own. **UTF-8 for Excel (with BOM)** is UTF-8 with the
invisible marker Excel on Windows needs to show accents correctly. Files
written without that window (the command line, batch convert, the SQL panel's
export) take the one under **Settings > Saving files > Write options > CSV /
TSV**. When a value holds a character the chosen set cannot store, nothing is
written, see **Saving a CSV** in the Saving section.
"#;

pub const ONLINE_DOCS: &str = r#"# Online Documentation

The full documentation lives at:

<https://thorstenfoltz.github.io/octa/>

It is built from the `docs/` folder of the repository and published on
every release, so it always describes a released version. This in-app
dialog ships inside the binary and therefore always matches exactly the
build you are running - if the two ever disagree, this one is right about
your build and the site is right about the latest release.

What is on the site and not here:

- A user guide sorted by task, which lists for each job where it lives: in
  the app, on the command line, and as an MCP tool.
- Screenshots of every dialog and view.
- The complete command-line reference, one page per flag, plus the man
  page.
- The MCP tool reference, one page per tool, with request and response
  examples.
- The settings reference with every TOML key.
- Installation and packaging notes for Linux, Windows and macOS.

Source repository: <https://github.com/thorstenfoltz/octa>
"#;

pub const NAVIGATION: &str = r#"# Navigation & Selection

- **Arrow keys** move the selected cell.
- **Scroll wheel** scrolls vertically; **Shift + Scroll wheel** scrolls
  horizontally.
- Click a **row number** to select the entire row (Ctrl+click adds; Shift+click
  picks a range).
- Click a **column header** to select the entire column.
- **Ctrl+A** selects all rows (when no text editor is focused).

Jumps and extends:

- **Ctrl+Shift+Arrow** jumps the selected cell to the first/last row or column.
- **Ctrl+Arrow** extends the row or column block by one in that direction.

Use the navigation field in the bottom status bar (**Ctrl+G**) to jump to a
cell by `R5:C3`, `R5`, `C3`, a row number, or a column name.

## Zoom

The zoom level always shows at the right end of the status bar, 100%
included, between a **-** and a **+** button. Click either to zoom out or in
by one step, or click the percentage to go back to 100%. **View > Zoom** has
the same buttons, plus **Reset (100%)** once it is not at 100%. **Ctrl+Plus**
and **Ctrl+Minus** step between 25% and 500%, and **Ctrl+0** goes back to
100%. A step is 5% unless you change it under **Settings > Appearance > Zoom
step**, anywhere from 1% to 25%. Zoom scales the whole window and Octa starts at the
zoom you last used; the size it scales is **Font size** under **Settings > Appearance**.

## Resizing rows and columns

- **Drag the right edge** of a column header to resize the column;
  **double-click that seam** to fit the column to its widest visible value,
  and **Ctrl+Shift+W** fits every column at once.
- **Drag a row's bottom edge** in the row-number gutter to give that row its
  own height; **double-click that seam** to fit the row to its content, and
  **Edit > Auto-fit all rows** fits every row at once (unbound by default;
  give it a key under Settings > Shortcuts).
- **Drag the bottom edge of the `#` corner** to set the height of every row
  at once; double-click it to fit them all, hand-dragged rows included.

Widths and heights are per tab and session-only.

Fitting a row means showing its whole value, so any of the fit gestures
switches **Settings > Table View > Cell line breaks** on if it was off; long
values then wrap inside the cell. The status bar says so. A row is measured
when it first comes into view and counts as one line until then, so on a long
table the scrollbar settles as you scroll. Dragging a row taller by hand does not
change that setting: with line breaks off the extra space simply stays
empty, the same as a column dragged wider than its content.

## Split view

**View > Split view** cuts the table into two bands, one above the other,
so you can keep row 12 in sight while you read row 900,000.

**View > Split side by side** does the same the other way round: two bands
next to each other, so you can read the first column beside the last one.
Freezing columns solves part of the same problem by pinning the leading
columns; this frees both bands to sit anywhere in the table.

The two entries are checkboxes and are mutually exclusive: clicking the one
that is not showing switches orientation in a single click, and clicking the
active one turns the split off.

Every band scrolls on its own, both up and down and left and right. Two bands
showing the same cells would be no use, so nothing is locked together. Each
band has its own scrollbars, and dragging one moves that band alone. Drag a
divider to resize the bands either side of it; no band can be squeezed below
about 80 pixels.

Hold **Alt** and the wheel moves every band at once, for walking several bands
down the table in step. Alt+Shift+wheel does it sideways. Each band still stops
at its own end. Ctrl+wheel zooms and Shift+wheel scrolls sideways, so Alt is
the one left for this.

**View > Add pane** cuts one more band out of the split, up to 6, and
**Remove pane** takes one away down to two. Both are greyed out until the
view is split, and at their limits. Changing the count re-spaces the dividers
evenly. The orientation entries keep the count, so four stacked bands become
four side-by-side ones in one click.

Every band is the same table: same columns, widths, frozen band, filters,
sort, marks and edits, and the selection spans all of them, so a range from
row 12 down to row 900,000 is one selection.

The keyboard and the mouse wheel act on the band the pointer was last over,
so one arrow press moves one selection and one wheel notch scrolls one band.
The split is per tab and session-only, like column widths, and applies to
the table view only.
"#;

pub const EDITING: &str = r#"# Editing & Undo/Redo

- **Double-click** a cell to start editing; the current text is selected so
  you can type to replace it, or click to position the cursor.
- Click outside the cell or press **Tab** / **Enter** to confirm; **Escape**
  cancels.
- Or just type: click a cell once and start typing, and what you type
  replaces the value. **Enter** stores it and moves to the cell below, so a
  column of numbers needs no mouse. **Enter** or **F2** on a selected cell
  opens its current value instead of replacing it.
- **Undo** (Ctrl+Z) and **Redo** (Ctrl+Y) cover cell edits, row/column
  insert/delete/move, and colour marks. Both are also available in the **Edit**
  menu and remappable in **Settings > Shortcuts**.

Structural edits:

- **Edit > Insert row** adds a new empty row below the selected cell.
- **Columns > Insert column** opens a dialog to add a column (name + type).
- **Edit > Delete row** removes the selected rows. **Columns > Delete columns...** opens a dialog where you tick the columns to delete and confirm.
- **Right-click a column > Delete column** deletes that column at once, without asking. **Ctrl+Z** brings it back. With several columns selected, right-clicking one of them offers **Delete selected columns**, which deletes them all; one **Ctrl+Z** brings them all back.
- **Edit > Move row up/Down** and **Columns > Move column left/Right** reorder data.
- **Edit > Discard all edits** reverts all unsaved changes.
- **Drag a column header** to reorder columns.
- **Double-click a column header** to rename it inline.
- **Right-click a column header** to change the column data type.

## Fill with a series

**Edit > Fill series...** (also on the cell right-click menu) fills the
selected cells of a column with a series. Select two or more cells in a column
(Ctrl+click or Ctrl+Arrow) or a whole column by its header first. Rows hidden
by the search or a filter are skipped. The cells fill in the order you see
them.

The dialog guesses from the first selected cells and you can change it:

- **Numbers**: a start plus a step. Negative and decimal steps work.
- **Numbers on an ID**: the digits at the end count on and keep their zeros,
  so `INV-0998` is followed by `INV-0999` and `INV-1000`.
- **Dates**: a step in days, weeks, workdays (Monday to Friday), months or
  years. Months keep the day and stop at the month's end, so 31 January gives
  29 February, then 31 March. Timestamps keep their time.
- **Repeat the first cells**: the first cells repeat down the rest.

The preview shows the first values. **Fill** writes them all as one step, so
one Ctrl+Z reverts the whole fill. Values go through the paste path, so the
column's type still applies. On a database tab they become pending changes.

## Starting from nothing

- **File > New table...** asks how many columns and rows to start with
  (3 x 1 by default) and opens a blank, editable grid in a new tab, the
  way a spreadsheet opens a blank sheet. Columns are named `col1`, `col2`,
  ... ; rename them, add rows or columns with the tools above, then
  **Save** to any writable format. Nothing exists on disk until you save.
  Pasting data that needs more rows or columns than the grid has makes it
  grow to fit; rows and columns the paste does not reach stay empty.
  Unbound by default; give it a key under **Settings > Shortcuts**.
- **File > New file...** opens an empty text tab instead: type or paste
  CSV, JSON, Markdown or any text, then save it as a file.
- In the SQL panel, `CREATE TABLE` does the same from a statement; see
  **SQL View**.

## Copying

**Ctrl+C** copies the current selection (single cell, row block, column
block, or free multi-cell selection) as tab-separated values.

A copy takes the rows the table shows. Rows the current filter or search
hides and rows you hid stay behind, so a selected column copies only the rows
on screen, and a block of cells across a filtered table comes out without
blank lines for the rows in between. Hidden columns come along, as in a
spreadsheet, unless you switch off **Copy hidden columns** under **Settings >
Table View**. **Ctrl+X** empties exactly the cells it copied, and one Ctrl+Z
puts them all back. The same rule holds for every **Copy as** format below.

A cell holding a tab or a line break is copied in quotes, the way a
spreadsheet copies it, so it pastes back as one cell, in Octa or in a
spreadsheet. Pasting reads such quoted cells too.

**Ctrl+V** pastes tab-separated text starting at the selected cell, and one
Ctrl+Z takes the whole paste back. When the block has more rows or columns
than the table, the table grows to fit it, as a spreadsheet does: new rows
at the end, new columns named `col4`, `col5`, and so on. A smaller block
leaves the cells past it as they were. A database tab and a table whose rows
are still loading stop the paste at the table's edge instead: new columns
would change the table on the server, and rows added after the loaded part
would land in the middle of the file.

**Edit > Copy as** (also in the cell / row right-click menu) copies the same
selection in another format:

- **Markdown table**: a GitHub-flavoured table with the column headers. Pipes
  and line breaks in cells are escaped so the table stays well-formed.
- **IN list**: a SQL list such as `('A-17', 'B-22')`, ready to paste after
  `WHERE id IN`. Empty cells and repeats are left out. Text is quoted with
  inner `'` doubled; numbers stay bare only when every value is a number, so
  a code column holding `007` keeps its leading zero.
- **JSON**: an array with one object per row, keyed by column name. Numbers
  and true or false stay typed, empty cells become `null`, and a repeated
  column name gets `_2`, `_3` and so on.
- **SQL INSERT statements**: one `INSERT` per row. The table is named after
  the database table, otherwise after the file, otherwise `data`.

Markdown, JSON and INSERT take the selection the way Ctrl+C does and include
the column headers: selected rows, else columns, else cells, else the single
cell. HTML is not offered, because the clipboard can only carry plain text
here. Each format has an unbound shortcut under **Settings > Shortcuts**.

## Invisible characters

**View > Show invisible characters** marks the whitespace inside text cells:
`.` a space, `->` a tab, `_` an unusual space (non-breaking, narrow, em or en
space), `|` a character with no width (zero-width space or joiner, byte order
mark), `CR` a carriage return. Spaces at the start or end of a value and all
unusual characters get a coloured background, since they are the usual reason
two values that look equal do not match. A space between words and a tab are
only marked, so you can tell which one made a gap. The data is not changed.

## Number display

Numeric columns show **thousand separators** by default
(`1,234,567.89`), and so do the numbers in SQL results. This is display-only; saved/exported data keeps raw
values. Toggle it, or switch English (`1,234.56`) vs European
(`1.234,56`) style, under **Settings > Table View** (**Thousand
separators** + **Number style**).

Right-click a numeric column header (or **Columns > Number format...**) for
a per-column **rounding format**. The dialog applies live (no Apply
step) and is movable/resizable. Type the number of **Decimals** (empty =
Auto; a negative count rounds before the decimal point, e.g. -2 = nearest
100) and pick a rounding mode (Normal / Up / Down). Fixed decimals pad
with trailing zeros. Formats are display-only and per-tab; on **Save**
Octa asks whether to write rounded values or full precision.

## Write options

**Settings > Saving files > Write options** controls how Octa writes files, as
opposed to what it writes. It holds one expander per format, since no
control in it applies to more than one: **Parquet** gets compression,
rows per row group, dictionary encoding and column statistics; **CSV /
TSV** gets the delimiter, quoting, line endings and whether to write a
header row; **Excel** gets the two `.xlsx` switches, include formatting
and keep formulas. Open the group for the format you are writing.

Parquet is written with **zstd** compression by default. Uncompressed
Parquet is only about 1.6x smaller than the same data as CSV, where zstd
reaches roughly 5x, and it costs about 1% more write time and 3% more
read time to get there. Pick `uncompressed` here if you need it; every
codec stays available.

The CSV delimiter applies to CSV files. Left at a comma, each file keeps
the delimiter it was opened with, so a semicolon file stays a semicolon
file. A `.tsv` is always written tab-separated whatever the setting says,
since that is what the format means; set a different delimiter and save
as `.csv` if you want it.

Save as uses these settings, apart from what its own window asks for a text
file (separator, decimal mark, character set); the Batch convert dialog
shows the same controls in a **Write options** expander that applies to that
run only. On the command line the two Parquet knobs are `--compression`
and `--row-group-size`, and leaving them off uses these same settings, so
a conversion in the terminal writes the same file the app would. That
covers the CSV knobs too: a `--convert` in the terminal picks up the
delimiter, quoting, line endings, header row and character set saved here.
`--encoding` picks another character set for one run (for a CSV, TSV, text or
fixed-width target; any other is refused), and
`--replace-unstorable` writes the closest plain letter for what it cannot
store.

The File internals tab is the other half of this: it shows how an
existing file was written, including whether it is compressed at all.

## Whitespace trimming on load

With **Trim whitespace on load** on, Octa strips leading/trailing
whitespace from string cells **and column titles** when a file opens
(interior spaces are kept), and shows a banner listing which columns
changed. Both the trimming and the banner are under
**Settings > Opening files**.

## Dates on load

With **Settings > Opening files > Detect dates on load** on, a text
column that holds nothing but dates becomes a date column when the file
opens, so it sorts and filters as dates. It is **off by default**, and
then nothing looks for dates on its own, not even **Use as header row**.
Workbooks (Excel, ODS) are left alone either way: their cells say whether
they hold dates, and a date written as text stays text, as Excel keeps it.

When it is on, the check runs in the background with the read, so the
window keeps responding. A column is ruled out on its first thousand
values, so only columns that look like dates are read in full: at five
million rows three to four seconds per date column. Ticking it asks first
and says so.

With it off, **Columns > Detect dates** runs the same check on the open
table, in the background, and one Ctrl+Z undoes it. **Change type**
converts a single column.

A date and time column whose values all carry one zone keeps that zone:
its type names it and its cells show the time as written. A date and time
column that mixes time zones, or has values with a zone
beside values without, stays text and is listed in a banner with a
**Change type...** button, where you decide how to read it. With
**Detect dates on load** on, **Use as header row** and **First row is
header** check dates again and show the same banner.

## Times and durations on load

With **Settings > Opening files > Detect times and durations on open** on
(the default), a text column of clock times (`14:30`) opens as a Time
column and one of amounts of time (`30:15:00`) as a Duration column. See
**Times and Durations**.

## European numbers on load

A German or French export writes amounts as `1.234,56`. Octa recognises
both that and the English `1,234.56` when a file opens, and reads such
columns as real numbers, so they sort by size, sum, chart and take part
in SQL arithmetic instead of sitting there as text.

The decision is made per column, not per cell, because one value on its
own can be undecidable: `1,234` is one thousand two hundred and thirty
four in a European file and one point two three four in an English one.

- Columns that can only be read one way are converted, and a banner
  names them. **Okay** keeps the conversion, **Dismiss** puts the
  original text back.
- Columns that could go either way raise a small dialog with sample
  values and three answers: European, English, or leave as text.

Groups after the first must be exactly three digits, which is why
`31.12.2024` is never read as a number: it stays text, or becomes a
date with **Detect dates on load** on.

A whole number written with a leading zero, such as the postcode `01067` or
the part number `0007`, is a code, not a number: its column stays text, so
the zeros survive a save or a conversion to Parquet or Excel. A lone `0` and
`0.5` are still numbers.

A file that states what each column holds keeps it: text in a Parquet, Arrow,
ORC, Avro, SQLite or DuckDB file stays text, so a version `1.10` there does not
become 1.1. So does a text cell of an Excel or ODS workbook, as Excel and
LibreOffice keep it: a column of numbers stored as text opens as text, dates
and times written as text too. Use **Change type** to turn such a column into
numbers or dates.

Saving an edited file is described under **Saving**.
"#;

pub const EDIT_AUDIT_TRAIL: &str = r#"# Edit Audit Trail

A docked panel listing every pending (unsaved) cell edit in the active
table: which row and column, the value before and the value after. Open
it via **Edit > Edit audit trail**.

Pending cell edits only - structural changes (rows or columns added or
removed) are not listed, since the trail follows the same overlay of
edited cells that Save writes out and Discard all edits clears.

## Controls

- **Jump** - select that cell in the table and scroll it into view. If
  the row is currently hidden by a filter, the cell is still selected,
  it just cannot be scrolled to since there is nowhere on screen to put
  it.
- **Revert** - undo just that one edit, back to its original value,
  without touching any other pending edit. This goes through the same
  path as any other edit, so it is itself undoable/redoable with
  Ctrl+Z/Ctrl+Y. Disabled in read-only mode, with a tooltip explaining
  why; viewing the trail is never gated.
- **Copy as SQL** - copy every pending edit to the clipboard as UPDATE
  statements, one per edited row, addressed by the row's key. Only the
  columns you actually changed are written, and the WHERE clause uses
  the key's ORIGINAL value, so an edit to a key cell still finds the
  row where the server still has it. Copying changes no data, so it
  works in read-only mode too.

For a tab read from a live database, the statements carry that
connection's dialect, schema and table name and are ready to run. For a
file, there is no key to target rows with, so the statements match on
the first column's original value and are named after the file: the
panel says so above the button, and the result is a starting point to
edit, not a script to run as-is.

**Settings > Panels > Edit audit trail position** picks which edge of
the window the panel docks to.
"#;

pub const FORMULAS: &str = r#"# Formulas

Cells support simple Excel-like formulas starting with **=**.

- **Cell references**: A1, B2, AA1, etc. (column letter + 1-based row number;
  the column letter appears in each header).
- **Operators**: `+`, `-`, `*`, `/`.
- **Parentheses**: `(A1 + B1) * 2`.
- **Signs**: `-A1`, `2*-(A1+B1)`.
- **Numeric literals**: `=A1 * 1.5`, `=A1 * 1e6`.

When inserting a column via **Columns > Insert column**, you can type a formula
into the **Formula** field. The formula is treated as a row-1 template and
applied to every row (e.g. `=A1+B1` becomes `=A3+B3` on row 3). The `=` is
optional there. The column letters are the ones you see while you type, also
when the new column goes in front of them.

A formula is read as a whole or not at all. In the dialog, one that Octa cannot
read is named in red and **Add** stays greyed. In a cell, the text you typed
stays as it is.

Formulas calculate with the digits you see: `0.1 + 0.2` is 0.3, and long
numbers keep every digit. A division that never ends, such as `1 / 3`, is
rounded to about 16 digits.

Rows that divide by zero stay empty in the new column, and a banner above the
table says how many. In a cell the typed formula stays as text.
"#;

pub const SORTING: &str = r#"# Sorting

Click a column header to sort by that column ascending; click again for
descending, and a third time to clear the sort. Sorting applies to the
filtered view, so search first and then sort.

## Sort text: letter by letter or natural

**Settings > Table View > Sort text** decides how text sorts. The default,
**Letter by letter**, compares character by character, so file10 comes
before file2. **Natural** counts the numbers inside text as numbers: file2
comes before file10, and v1.9 before v1.10. Numbers and dates sort the same
either way. A database tab sorted on the server and a large file keep letter
order, and the status line says so while Natural is on. A recipe sort step
records the choice and replays that way on any machine.

## Sort by several columns

For a multi-level sort, open **Columns > Sort by columns...**. The dialog
holds an ordered list of sort keys, each a column and a direction. The
first key is the primary sort; later keys break ties (so, for example,
sort by department ascending, then by salary descending).

Use the **^** / **v** buttons to reorder the keys, **Add column** for
another key, and **x** to remove one. **Apply** sorts the table in place.

**Sort by your own order.** For values with an order of their own
(Low, Medium, High, weekdays, month names), click **Custom order** beside
a key. A list of the column's values opens under the keys: drag a value
by its handle, or use the arrows, to put it where its rows should go.
**Weekdays** and **Months** put day and month names in calendar order,
short or long, in your language and in English; **Usual order** drops the
list. Case does not matter. Values not in the list come after it, in the
usual order, and **Descending** turns the list around. A recipe records
the order. Greyed out on a database tab sorted by the server and in
large-file mode, which know only the usual order.

On a database tab that holds only part of its table, the database sorts
the whole table, and the rows are fetched again in that order.

## From the menu

**Edit > Sort rows > Sort A -> Z** and **Sort Z -> A** sort the rows by the
column of the selected cell, the same as clicking its header.

## Sorting the columns themselves

**Columns > Sort columns A -> Z** and **Sort columns Z -> A** reorder the
columns by name and leave the rows as they are.
"#;

pub const TABS: &str = r#"# Tabs & Folder Sidebar

Every opened file has a tab, even when only one is open. Hovering a tab
reveals the full file path, useful when several tabs share a file name.
Drag a tab along the tab strip and drop it where it should go to change the
order.

**Rename a tab.** Right-click a tab and choose **Rename tab...** (or press
Ctrl+Alt+T) to give it any label you like. This changes only what the tab shows; the
file path and the name on disk are unchanged, and hovering the tab still reveals
the full path. Clear the name to go back to the file name.

**File > Open directory...** opens a folder browser docked as a sidebar (left
by default; switch to the right under **Settings > Directory Tree**). Click
any file in the tree to open it in a new tab. **File > Close directory**
hides the sidebar without touching the open tabs.

By default the sidebar lists only sub-folders and files Octa can open, so a
folder full of unrelated files stays readable. Turn off **Show only openable
files** under **Settings > Directory Tree** to list every file instead.
Files without an extension are hidden while the filter is on.

## Git marks

When the folder, or a folder beneath it, is a git repository, the sidebar
colours what git knows about. **Uncommitted changes** show in the warning
colour with a letter after the name (M modified, A added, D deleted, R
renamed, U untracked; ignored files are never marked). **Changes on this
branch** show in the accent colour with a `*`: files committed on the
current branch since it forked from the base branch. A file with both keeps
the warning colour and shows `M*`. Folders take the colour of anything
beneath them, without a letter. Hover a marked row for the state in words.

The base branch is `master` unless changed under **Settings > Directory
Tree**; a repository without it is compared against `main`, and without
that too the branch mark is absent and the root folder's hover says so.
Either mark can be switched off on its own. Marks refresh on open, on save,
on window focus and every ten seconds while the sidebar is visible (a
setting; 0 leaves only open and save), always on a worker thread.

For multi-table databases (SQLite, DuckDB), a picker dialog lists tables and
their row counts before any data loads. Click a table to see its columns.
**Open table** or a double-click on its name opens that one; tick several (or
press **All**) and **Open ticked tables** opens each in its own tab.

Views come after the tables and carry a dimmed **view** behind their name,
without a row count, since counting would run their query. A view opens
read-only, because its rows come from a saved query and an edit would have
nowhere to go. To change them, use **File > Save as** with a format such as
CSV and leave the tab on the new file.

## Files opened from outside Octa

While Octa is open, double-clicking a file in Explorer, Finder or your file
manager, or running `octa sales.csv` in a terminal, adds a tab to that Octa
and brings its window forward. If the system will not let a window jump in
front of what you are doing (Windows and Wayland sometimes refuse), its
taskbar entry flashes instead. Starting Octa without a file still opens a
second window. **Settings > Window > Open files in the running Octa** turns
this off; it takes effect at the next start.

On macOS, Finder lists Octa under **Open With** for the data formats it
reads, without making it the default app. Opening a file from there, double
clicking one Octa is the default for, or dropping one on Octa's Dock icon
opens it in a tab, also when Octa was not running yet. Finder always hands
the file to the Octa already open, whatever the setting says.
"#;

pub const REFRESH_TAB: &str = r#"# Refresh a Tab

**Refresh** reads a tab's source again: the file on disk, the database table,
the cloud object or the API endpoint the tab came from. Press Ctrl+R for the
active tab, or right-click any tab and choose **Refresh**.

By default Octa asks where the fresh data goes:

- **Refresh this tab** replaces the tab's contents. The tab keeps its place,
  its pin and its name.
- **Open in new tab** leaves the tab alone and opens the fresh read beside it.

Tick **Don't ask again** and the button you click next becomes the rule. To be
asked again, set **Settings > Opening files > On refresh** back to **Ask each time**.
A tab with unsaved changes always asks, because refreshing it in place throws
those changes away.

A tab with one sheet of a workbook, or one table of a database file, reads just
that sheet or table. A cloud tab downloads the object again rather than
rereading the old copy. Result tabs worked out inside Octa (SQL results,
summaries) have no source, so **Refresh** is greyed out for them.

The read runs in the background; the tab only changes once the data has
arrived, and keeps what it had if the read fails.

A cloud tab refreshed while its **Save** is still being uploaded waits for the
upload first. If the upload fails, the tab is not refreshed and keeps your
changes as unsaved.

## Follow a growing file

A program that appends to a file, such as a log writer or a data logger, can be
watched live. Open the file, then choose **View > Follow file**.

- Works for a CSV, TSV, JSON Lines or log file read from a plain file on this
  computer. Where it does not apply, the entry is greyed out and its tooltip
  says why: not a local file, another format, large-file mode, or a tab that
  holds only part of the file (load the whole table first).
- Octa checks the file every second and adds only the new rows. A half-written
  last line waits until its line break arrives, so only complete lines appear.
- New rows are highlighted with the same colour and duration as the SQL change
  highlight (**Highlight SQL changes** and **Highlight duration (seconds)** in
  **Settings > SQL**).
- The view jumps to the new rows only when it was already at the bottom. If you
  scrolled up to read something, it stays where it is.
- If the file gets shorter, or is replaced by another file, the tab reloads
  from the start. A tab with unsaved edits does not reload, because that would
  lose them. It stops following and says so instead.
- Following stops at the row limit from Settings and shows a message.
- A **Following** pill appears in the status bar. Click it, or choose
  **Follow file** again, to stop.

Known limitation: when a followed file is replaced and the tab reloads, rows
written while the file is being read again can be missed. Refresh the tab once
the writer has finished to be sure of the full content.

## Auto-refresh

Choose **View > Auto-refresh...** on a tab read from a database or an API
connection to read it again at a fixed interval. The entry is greyed out for
any other tab.

In the dialog, type the number of seconds into **Every (seconds)** and click
**Start**. **Stop** ends it, **Cancel** closes the dialog.

- The interval counts from the end of one read to the start of the next, so
  reads never overlap, even when the server is slow.
- Intervals below the minimum are refused. The minimum is **Minimum
  auto-refresh interval (seconds)** in **Settings > Databases** (5 by default).
  BigQuery, Athena and Snowflake bill every read, so they use **Minimum on
  billed engines (seconds)** (60 by default). For those engines the dialog also
  warns once per session that every read is billed.
- Changed rows are highlighted, using the same setting as above. Octa matches
  rows by the connection's key columns when it has them, and by position
  otherwise.
- While the tab has unsaved edits, auto-refresh pauses, and a result that
  arrives after you started editing is dropped with a message. Your edits are
  never overwritten.
- If a read fails, Octa simply waits for the next one.
- The status bar always says where the tab stands. A filled dot and
  **Auto-refresh N s** while it runs, or a paused message while edits are
  pending: click to stop. A hollow dot and **Auto-refresh off** otherwise: click
  to set an interval. On a tab with no database or API behind it the entry is
  greyed, and hovering it says why.

Neither Follow file nor Auto-refresh is saved with the session. After a
restart, switch them on again.
"#;

pub const SIDEBAR_SEARCH: &str = r#"# Sidebar Search

The **Databases** and **Cloud** sections of the sidebar have a search box
under their header.

**Filter as you type.** The tree narrows to names that contain the text, in
any case. A schema or folder with a match below it opens by itself; one whose
own name matches shows everything inside it. Connections always stay listed.
This only covers what the tree has already loaded, so it is instant.

**Search all.** Press Enter or click **Search all** to look through the parts
you have not opened yet, in the background:

- Databases: every table of every expanded connection. Most engines answer
  this with one catalogue query per connection (or per catalog), so it takes
  seconds. BigQuery, Athena and catalogs without an `information_schema`
  are walked schema by schema instead, stopping after 500 schemas.
- Cloud: every file and folder below every expanded connection (inside the
  opened buckets, for a whole-account connection), stopping after 10,000
  objects. Type a `/` to match the whole path instead of the name, for
  example `2024/sales`.

**Cancel**, next to the spinner while it runs, stops the search at once and
drops what it had found so far. The matches appear as a list under the box,
each with where it lives. Click a table or file to open it; click a folder to
open the tree down to it. Only expanded connections are searched, because
opening a connection is what connects to it and may ask you to sign in.
"#;

pub const MY_ADDRESS: &str = r#"# My IP address

A database server or a bucket often lets in only the addresses on its
firewall list. To get onto that list you need the address the server sees
you at. **Help > My IP address...** shows it, and so does the **My IP
address...** button beside **Test connection** in the database and cloud
connection forms.

The window has four rows:

- **Internet IPv4** and **Internet IPv6**: the addresses servers on the
  internet see this computer at. This is the one a firewall rule needs.
- **This computer IPv4** and **This computer IPv6**: the addresses this
  computer has on its own network, the one it uses on its way out. A server
  in the same office or the same cloud network sees this one instead.

Each row has a **Copy** button. A row reads **None** when there is no such
address, for example when your network has no IPv6. It reads **Could not
ask** when you have such a connection but no server answered. The reason is
below the rows, and **Ask again** tries once more.

## Where the internet address comes from

A router between you and the internet hides the internet address from this
computer, so Octa has to ask a server out there. It asks the service
ipify.org, over IPv4 and over IPv6, when the window opens and when you click
**Ask again**, never otherwise. `api64.ipify.org` is asked first. If it does not
answer, `api.ipify.org` (IPv4) or `api6.ipify.org` (IPv6) is next, then the
first one again, 5 seconds each at most. The request carries Octa's version and
nothing else. This computer's own addresses are read locally, and nothing is
sent for them.

## When the address is not the one the server sees

- **VPN or proxy.** Behind a VPN or a proxy the server sees the VPN's or the
  proxy's address. With the VPN on, the window shows that address, which is
  usually what you want. Switch the VPN off and the address changes.
- **SSH jump host.** A connection that goes through an SSH jump host reaches
  the database from the jump host, so the firewall has to let in the jump
  host's address, not yours.
- **IPv6 addresses change.** Many computers pick a new IPv6 address about
  once a day for privacy. A firewall rule for IPv6 therefore often names the
  network (for example the first 64 bits, written `/64`) rather than one
  address.
- **Home and mobile connections.** Many providers hand out a new IPv4
  address now and then, for example when the router restarts.
"#;

pub const TILES_AND_GROUPS: &str = r#"# Tiles and Tab Groups

Two ways to tame a crowded tab strip: **tiling** shows several tabs at once,
side by side, stacked or in a grid, and **groups** gather related tabs under a
named, coloured chip that you can fold away.

## Tiling

1. Select two or more tabs with Ctrl+click (one at a time) or
   Shift+click (a range).
2. Right-click one of them, or open **View > Tile tabs**, and pick a layout:
   **Side by side**, **Stacked** or **Grid**.

The tabs now share the work area. The focused tile has an outline, and that
tab is the active tab: the menus, toolbar, status bar, SQL panel, sidebars and
the assistant all act on it.

- A click anywhere in another tile, with the left or the right button, focuses
  it.
- The mouse wheel scrolls the tile under the pointer. Keys go to the focused
  tile.
- Drag the line between two tiles to resize them (a tile never gets narrower
  than 120 px). Double-click the line for an even split.
- Right-click a tiled tab for **Layout** (the three layouts again) or
  **Untile**. **View > Untile** does the same for the active tab, and a tiled
  group has **Untile** on its chip.
- A small marker in the tab bar shows which tabs are tiled.

The three layouts differ in how they use the space:

- **Side by side** puts every tab in one row, as columns.
- **Stacked** puts every tab in one column, as rows.
- **Grid** uses rows and columns, as evenly as they fit. Four tabs become two
  rows of two, and six become two rows of three. When the count does not fill
  the grid, the last row keeps a free cell. Two tabs in a grid would look exactly
  like side by side, so **Grid** is greyed until you tile three or more.

Clicking a tab outside the set shows that tab alone; clicking a member of the
set shows the whole set again. You can have several sets, but a tab belongs to
at most one. Closing a member drops it from the set, and a set left with one
tab dissolves.

## Tab groups

Drag a tab onto another tab to group the two, or right-click a tab and choose
**New group...** for a dialog. That group takes the right-clicked tab, or your
Ctrl+click selection when it contains that tab. Give it a name (the default is
Group 1, Group 2, and so on) and one of twelve colours.

A coloured chip with the group's name sits before its tabs, and each member is
underlined in the same colour. Hovering a member names its group.

- **Click the chip** to fold or unfold the group. Folding while a member is
  active moves to the nearest tab outside the group. Octa refuses to fold when
  every tab is in the group.
- **Right-click the chip** for **Rename and colour...**, **Tile group** (the
  three layouts), **Untile**, **Ungroup** and **Close group**. Close group asks
  about unsaved changes one tab at a time.
- **Right-click a tab** for **Add to group** (every group, plus **New
  group...**) and **Remove from group**.
- **Drag a tab onto another tab** to group them, no dialog needed. Two loose tabs
  start a new group with the next free name and colour, which you can change
  from the chip. Dropped onto a member of a group, the tab joins right after that
  member. Dropped onto a chip, it joins at the end of that group, folded or not.
  What it would land on lights up in the group's colour while you drag.
- **Drag a tab to the edge of another tab** to only move it, with the insertion
  line showing where. Between two members it joins their group, and out of a
  group it leaves. A member dropped next to its own group stays in it.
- **Drag the chip** to move the whole group.

## Tab colours

A tab can have a colour of its own, whether it is in a group or not:
right-click the tab, choose **Colour** and pick one of the twelve colours
groups use. The tab fills with it, faintly while another tab is active and
fully while it is the active one. **No colour** in the same menu takes it off.
A tab in a group shows both: its own colour as the fill, the group's as the
line under it. The colour stays when the tab is refreshed.

## Reopen last session

With **Settings > Opening files > Reopen last session** on, groups, tile
sets and tab colours come back after a restart. A member that fails to reopen
drops out, and a group or set left with fewer than two tabs is not restored.
See Reopen last session under Pinned Tabs.

## Shortcuts

Seven actions are available and unbound by default: New tab group, Next tab
colour (the active tab's next colour, none after the last), Ungroup tabs, Tile
tabs side by side, Tile tabs stacked, Tile tabs in a grid and Untile tabs.
Bind them in **Settings > Shortcuts**.
"#;

pub const PINNED_TABS: &str = r#"# Pinned Tabs

Right-click any file-backed tab and pick **Pin tab** to lock it
against accidental closes. Pinned tabs:

- Show a 📌 prefix in the tab label.
- Hide the small × close button.
- Refuse to close on Ctrl+W (and through the unsaved-changes
  prompt). Unpin via the right-click menu first.

## Cross-session persistence

Pinned tabs survive restarts: their file paths are saved in
`settings.toml` under `pinned_tabs` and reopened on next launch.
Files that no longer exist on disk are silently dropped from the
list. Scratch tabs (no source path) cannot be pinned; the menu
entry is greyed out for them.

## Pinning does not save a tab

Pinning does not change save semantics in any way. Closing the
application or closing the tab with unsaved changes still runs the
standard Save / Don't Save / Cancel dialog. The pinned tab reopens
on next launch with whatever is on disk, so any unsaved edits from
the previous session are gone if you didn't save them. Save with
Ctrl+S (or Save as) before quitting, or turn on Auto-save (see
Saving).

## Reopen last session

**Settings > Opening files > Reopen last session** (off by default) opens the files
again that were open when you closed Octa, like a browser restoring its tabs.
Moved or deleted files are skipped, and tabs without a file behind them
(results, charts) are not reopened. Unsaved changes are not kept. When you
start Octa by opening a file, that file is the one in front.

SQL editors come back too, with their text whether it was saved or not and
their `.sql` file, on the tab they were on, or on a blank tab when that tab
stays closed. Bringing an editor back connects to nothing and fetches nothing,
so results, libraries a query set up and the **Run on** choice stay behind. A SQL
panel you closed first does not come back, and with **Settings > SQL > Keep the SQL
editor open** off the editors end with Octa.

Cloud objects and database / API tabs need their own switch on top:
**Also reopen cloud objects** downloads each object again at every start
(time, and possibly data transfer costs), and **Also reopen database and API
tabs** queries each server again at every start, which can wake a warehouse
and cost money, or ask you to sign in again. Fetched library tables are kept
by a switch of their own, **Keep fetched tables when Octa closes** under
**Settings > SQL > Libraries**, which needs no Reopen last session. The list
and the editors' text are kept in `state/session.toml` in the settings folder,
readable only by your user; turning the setting off deletes it.
"#;

pub const PDF_EXPORT: &str = r#"# Export to PDF

**File > Export to PDF...** prints what the active tab is showing to a
paginated PDF: the grid, the Summary tab, the Data Quality Report and its
section tabs, a comparison, or any other result tab. They are all tables, so
they all export the same way. The same entry sits on a tab's right-click menu,
which exports that tab. A Markdown file prints as a document (see below).

## What ends up on the page

Exactly what you can see, and nothing you cannot: the rows the current filter
leaves, in the sort order on screen; the visible columns in their current
order; colour marks and conditional-formatting colours in the same palette the
grid paints; and unsaved cell edits, because the export reads the cells the way
the grid does. Values print as they are stored, without the thousands
separators the grid can add, the same as every other export.

## Pagination

Nothing is truncated to make the table fit. A long table pages down, a wide one
pages across, in reading order: all the columns of the first band of rows, then
the next band.

- The header row repeats on every page.
- Frozen columns repeat on every page across, so a page of columns 40 to 48
  still tells you which record you are looking at. Freeze them first
  (right-click a column header > Freeze columns up to here).
- A footer on every page carries the file name, the page number and the row
  range, plus the column range when the table needed more than one page across.
- A cell too long for its column is cut with an `...`; the width is measured
  from the first 200 visible rows.

## The dialog

- **Page size**: A4 or Letter.
- **Orientation**: portrait or landscape. Landscape fits more columns on a
  page, portrait more rows.
- **Describe the view on the first page**: adds a line under the title naming
  the active filter and the row and column counts. On by default.

The dialog tells you how many pages the export will be before you write it.
There is no row or column cap, so a five-million-row table really will produce
tens of thousands of pages: filter first, and let the page count tell you.

The title is the file name, or the tab label for a result tab. The document
chrome is English, like the HTML report, because these are files that travel
outside the app.

## Markdown documents

A Markdown file shown in the Markdown view (or the Raw view) prints as the
document the preview shows, not as its source lines: headings, paragraphs with
bold, italic, struck-through text, inline code and links, lists, quotes, code
blocks, tables and rules. Text wraps to the page, a long document continues on
the next page, a table that runs onto another page repeats its header row, and
every page has a footer with the file name and the page number. In the Table
view the file prints as the table you see there.

## Fonts

The PDF carries Octa's own fonts (Roboto for text, JetBrains Mono for code), so
it looks the same on every machine. Characters those fonts lack, such as
Chinese or Arabic, come from your system's fonts. Colour emoji cannot be
embedded in a PDF, so an emoji only prints where a plain font has it.

The Report is a different document, with charts and per-column sections,
written as HTML. To get that as a PDF, open it in your browser and print to
PDF; the browser lays out its charts properly.

A tab that holds only part of its source prints those rows, and a banner on the tab
says how many. **Load whole table...** gets the rest.
"#;

pub const SEPA_TRANSFER: &str = r#"# SEPA Transfer File

**File > SEPA transfer file...** writes the rows of the table as payments
into a SEPA credit transfer file (ISO 20022 pain.001), the XML file online
banking imports to send a batch of euro bank transfers at once. One row is
one payment. The table is never changed.

## The dialog

The upper half is the account the money leaves: **Account holder**,
**IBAN**, **BIC** (leave it empty unless your bank asks for one), the
**Execution date** (today to start with) and the **Format**:
pain.001.001.09 is the current one, pain.001.001.03 is for banks that do not
take the newer one yet.

The lower half says where each part of a payment comes from: **Payee**,
**Payee IBAN** and **Amount in EUR** are needed, **Payee BIC**,
**Reference** and **End-to-end ID** are not. Each is a column, or **Same for
every row** with a value typed beside it, so invoices to one supplier can
all go to one name and IBAN. The dialog starts on the columns whose names
say what they hold, such as iban, amount or payee.

It pays the rows the table shows, top to bottom, so a filter or a search
leaves rows out. A row with no payee, IBAN and amount at all is skipped.

## Checks first, then the file

**Save file...** checks every row before anything is written: each IBAN by
its check digits, each BIC by its shape, amounts above zero with at most two
decimals, names up to 70 characters, references up to 140, end-to-end IDs up
to 35, and a date not in the past. Text amounts such as 1.234,50 or
EUR 12,00 are read, with the decimal comma or point settled over the whole
column.

With any problem nothing is written, and every problem is listed with its
row number, so one pass fixes them all. Only then does the save dialog ask
where the file goes.

## The SEPA character set

Banks take only the letters a to z, digits, the space and / - ? : ( ) . , ' +.
Names and references are written in that set: German umlauts as two letters
(ae, oe, ue, ss), other accents dropped, & as +, the euro sign as EUR, and
anything else as a space.

## Kept for next time

The paying account and the format are kept once a file is written, so the
next file starts with them. Nothing else about the payments is kept.

## Limits

Euro credit transfers only, one execution date per file. Octa checks that an
IBAN is valid, not that its country is part of SEPA. A database tab or a file
still loading pays the rows loaded so far, and the dialog says so.

The same file comes from the command line with --sepa and from the MCP tool
sepa_transfer.
"#;

pub const SAVING: &str = r#"# Saving

- **File > Save** writes back to the original file (preserves format and
  settings).
- **File > Save as** lets you save to a new file, optionally in a different
  format. After you pick the file it may ask a few things first (see **Save
  as: the questions** below).
- **File > Save with password** writes the table into a password-protected
  zip (AES-256). Only a zip is written: `report.csv` becomes `report.csv.zip`.
  Octa opens it (File > Open); so do 7-Zip (Windows) and Keka (Mac). The zip
  tools built into Windows and Mac cannot, so a double-click will not work.
  See **Password-Protected Files**.
- **Format names:** the save picker names each format with a few words of
  purpose and lists the everyday formats first; hover a name for one sentence
  on it. Batch convert and Split into files use the same names. An opened
  `.xls` or `.xlsb` is saved as `.xlsx`; an `.xlsm` is saved into itself and
  keeps its macros.
- Closing a tab or quitting with unsaved changes prompts a confirmation
  dialog (**Save / Don't Save / Cancel**). Quitting asks about every modified
  tab in turn and shows each one while it asks; **Cancel** keeps Octa open.
- **A big table saves in the background** (more than about half a million
  cells): the window stays usable, the status bar says which file is being
  saved, and that tab is read-only until it is done. Octa hands the rows to
  the writer a slice at a time; for CSV, TSV and Parquet that is all the
  extra memory needed, while Excel, JSON and the other formats are written
  from a copy put together in the background, about as much memory again as
  the table. A backup or earlier version, when switched on, is copied in the
  background first, and nothing is written if that fails. The file is
  replaced only once every row is written; if the table changes before
  then, or you close the tab, the save stops and the file stays as it was.
  **Save** in the close or quit question saves in the background too, and
  the tab closes, or Octa quits, once the save worked. Saves into a SQLite,
  DuckDB or GeoPackage file are written while the window waits.
- **If something else changed the file** after you opened it, Save stops and
  asks instead of overwriting it: **Save anyway** writes your version over
  it, **Reload** rereads the file and drops your unsaved edits (as Ctrl+R
  does), **Cancel** touches nothing so you can Save as elsewhere and compare.
  Octa notices by remembering the file's modification time and size. Only
  Save is guarded; Save as writes where you point it. Auto-save skips such a
  tab rather than raising the prompt.
- **If only part of the file is loaded** (Octa stops at the maximum rows
  loaded on open and reads the rest as you scroll), Save and Save as both ask
  first, naming the numbers. **Load all rows** reads the whole file, then you
  save again. **Save anyway** writes only the loaded rows: over the file for
  Save, into the file you pick next for Save as. **Cancel** touches nothing.
- For SQLite / DuckDB sources, saves are diff-based: only the cells you
  changed are updated, deleted rows are DELETEd, new rows are INSERTed. If a
  row you changed is no longer in the file, because another program deleted it,
  the save stops, names the row and writes nothing. Schema changes
  (rename / add / drop column) are rejected; do those in another tool.
- DuckDB's lists, vectors, structs and maps show as text, such as `[0.5, 1.5]`
  or `{'x': 1}`, also in SQL results. You can edit them there, and a value that
  no longer fits its column stops the save. Saved to another format, they are
  written as that text.
- A DuckDB `VARIANT` column, where every value has a type of its own, shows as
  text too, but can only be read. The text does not say which type a value had,
  so a save never writes the column: the values stay exactly as they are, and a
  new row has none. If one of its cells was changed all the same, for example
  by a paste, the save stops and says so. To edit such a column in a DuckDB
  file, change its type to Text first. On a connection it stays read-only.
  Saved to another format, it is written as its text. A `VARIANT` column of a
  Parquet file reads the same way and can be edited, and saving the file stores
  it as text.
- Decimal columns keep every digit, and sort and sum as numbers. Parquet and
  Arrow files get a real decimal column, and the other formats hold the digits
  as they are. A value that does not fit the column stops a save to Parquet or
  Arrow with an error, and digits past the column's scale round. Numbers with
  a fraction in a text file are read as exact decimals too, and sums add them
  without rounding: see the Exact Numbers section.
- If a tab has a per-column **rounding format**, Save asks whether to write
  the rounded values or full precision. The in-memory table keeps full
  precision either way.
- **A time zone needs a file that can hold it.** Parquet, Arrow, DuckDB and
  Lance files can; Excel, CSV and every other format cannot, and a save to one
  of those asks first (see **Time zones** below).
- **Saving an Excel sheet writes into the workbook.** Only the cells you
  changed are written, into the cells they came from, and they keep their
  style. New rows at the end go below the table and take the style of the row
  above, new columns after the last one go beside it. A renamed column of an
  Excel table (**Insert > Table** in Excel) is renamed in the table and in
  every formula that uses it. A column whose type you
  changed is written in its new type: text turned into numbers becomes real
  numbers Excel can sum, text turned into dates becomes real dates. The other sheets, formulas, charts, pivot tables and macros stay, and
  Excel recalculates when it opens the file. LibreOffice shows the old results
  until you press Ctrl+Shift+F9 there, and Octa until one of the two has saved
  the file. Octa's own colours, number
  formats and rounding are not written there. The write runs in the
  background whatever the size: the status bar says which file is being
  saved, and the tab is read-only until it is done.
- **When cells are not enough, that save asks.** Deleting rows, inserting rows
  or columns between others, or removing columns changes the shape of the
  sheet. So does a file that cannot take single cells (a password, Strict Open
  XML, a sheet that is gone, a formula other cells share, a filled cell below
  or beside the table, an empty or repeated column name in an Excel table). **Save as a new file** keeps the workbook, **Replace the whole
  workbook with this table** makes the table its only sheet (not for an
  `.xlsm`), **Cancel** writes nothing. Auto-save never asks: it leaves the tab
  unsaved and the status bar says why.
- **Save as** to an `.xlsx` writes the active tab as its only sheet. To put
  several open tabs into one workbook, one sheet each, use **File > Export
  workbook...**. An `.ods` with several sheets asks before a Save, since Octa
  writes one.

**Values that do not fit their column.** You can type `n/a` into a column of
numbers, and most formats keep it. In a Parquet, Arrow or ORC file every column
has one type, and a value of another kind has no place there. A save to one of
those asks first and lists each column with its type, the number of cells and
the first value:

- **Save anyway** writes the file and leaves these cells empty. Your tab still
  shows the values. Octa remembers the answer for this tab, so the next Ctrl+S
  asks only when the list changes.
- **Cancel** writes nothing. To keep the values, turn the column into text with
  **Change type** and save again.

Typical cases are text in a column of numbers, dates or true/false, `2.5` in a
column of whole numbers, and a number too large for a small type such as
`Int8`. Save with password, Split into files, Harmonise, Batch convert and the
SQL panel's export cannot ask and put a message above the table afterwards, a
database export says it in its window. The command line prints a warning, the
MCP tools answer with `cells_left_empty`. Auto-save leaves the tab unsaved until
you have answered once.

**Time zones.** A date and time column can name a time zone, such as
`Timestamp(UTC)`. A save to a format that has no place for it asks what should
happen to the time zone of these columns:

- **Keep the date and time, lose the time zone** writes the date and time as
  you see it.
- **Keep as text with the time zone** writes text such as
  `2020-07-01 07:35:48 UTC`. Nothing is lost, but other programs read it as
  text. The column in your tab stays a date and time.
- **Put the time zone in a column of its own** writes the date and time and
  adds a text column with the time zone after the last column. You type its
  name; Octa suggests the date column's name with `_zone` at the end.

Nothing is chosen for you, and **Cancel** writes nothing. Octa remembers the
answer for this tab and this file. The first and the third choice change the
tab as well, which Ctrl+Z takes back. **Do not ask again** makes the answer
permanent; so does **Settings > Saving files > Time zones a file cannot hold**,
where you also set the ending of the zone column's name. Save with password,
Export workbook, Split into files and the SQL panel's export ask too. A sheet
whose zoned column you did not touch keeps what it has. Auto-save never asks:
it leaves the tab unsaved until you have answered once. Batch convert has the
choice in its dialog, the command line has `--time-zones lose|text|column`, and
both name the columns that lost their zone. A large-file tab writes the offset
behind every date and time of a CSV.

A CSV keeps a value such as `2020-07-01T09:35:48+02:00` the way the file wrote
it, so saving it as CSV or another text format changes nothing. Parquet, Arrow,
DuckDB, Lance, Excel, ODS, Avro, ORC, SPSS and dBASE store real dates. When
every value has the same offset, the column becomes a date and time in that time
zone there, and Excel, ODS, Avro, ORC, SPSS and dBASE ask the question above. When the offsets differ, or some
values have none, the column is written as text, every value as it was.

**Save as: the questions.** After the file picker, Save as asks only what
applies, all in one small window:

- **Which rows should go into the file?** Only while a search or filter hides
  rows. **All rows** writes the whole table; **Only the rows you see** writes
  just the rows that match right now.
- **Open the new file after saving.** On (the default), you carry on in the new
  file: the tab moves to it, or, when only the rows you see were saved, a new
  tab opens it. Off, the new file is only written and the tab stays on its own
  file.
- **How a CSV is written**, for a `.csv` file (below).

The first two can be switched off under **Settings > Saving files**: untick **Ask
every time** and pick the answer to use instead. Either way, that answer is
also where the question starts.

**Saving a CSV.** A CSV file is plain text with a separator between the
values, and the program that opens it has to expect the same separator. Save
as to a `.csv` lets you pick it in plain words:

- **Comma**: the international standard, what most programs and websites
  expect.
- **Semicolon**: what spreadsheet programs in Germany, France and most of
  Europe expect.
- **Tab**: a good choice when the values themselves contain commas or
  semicolons.
- **Vertical bar**: used by some databases and data tools.

Below it you pick how decimal numbers look (**1234.56** or **1234,56**) and
the **Character set** (see Character sets in Getting Started). **UTF-8 (recommended)**
suits almost every program; **UTF-8 for Excel (with BOM)** adds the invisible
marker Excel on Windows needs to show accents correctly. A TSV, text or
fixed-width file is asked for its character set too. A preview shows the
first lines exactly as they will be written. If a spreadsheet later shows
everything in one column, the separator was the wrong one: save again with the
other. A CSV that was opened from a file starts at that file's own choices;
anything else starts at what is usual for your language.

A plain **Save** writes a CSV back the way it came: its separator, its decimal
commas when Octa read its numbers the European way (`1.234,56`), its character
set, and its byte order mark when it had one. The defaults for files written
elsewhere (the command line, batch convert, the SQL panel's export) are under
**Settings > Saving files > Write options > CSV**.

**Saving a fixed-width file.** A fixed-width file has no separator: every
column takes the same number of characters on every line, padded with spaces.
Banks, payroll offices and older systems often send a layout sheet that says
how wide each column is. Save as to a `.fwf` or `.prn` asks for that layout
under **Columns**, one line per column: the **width** in characters (it starts
at the longest value or name, so nothing is cut), **Left** or **Right** for the
edge the values sit on (numbers start on the right), and **Fill with zeros**
for a right-aligned column whose free space should be zeros (`00042`, a minus
sign stays in front). **Write a header line** puts the column names first and
**One space between columns** keeps the columns apart; both are on so Octa and
other programs can find the columns again, switch them off when a layout sheet
gives every position. The **Preview** shows the first lines under a dotted line
that counts the positions (`1...5....10`). A plain **Save** of a fixed-width
tab uses the automatic widths with the header and the gaps.

Opening one, Octa finds the columns by the positions blank on every line and
reads the first line as the names. In a short file a space inside a value or a
name can line up on every line, so two stretches one space apart stay one
column when no name sits over the second (`2024-01-05 10:00`) or no value sits
under one of them while the name's words touch the space (`Unit price`). An
entirely empty column one space from its neighbour is joined to it the same
way, as the file cannot tell the two apart.

**Characters that do not fit.** UTF-8 and UTF-16 store every character, the
other character sets only their own. When a value holds one the chosen set
cannot store (an o with two accents in Windows-1252, a Chinese name in
Western European), **nothing is written** and your file stays as it was. A
window lists those characters with their row and column, or the column name
they are in, up to 50 and how many more. The lines can be selected, and
**Copy list** copies them. **Cancel** writes nothing; **Save with the closest
plain letter** saves again with every answer you gave before, writing `o` for
the o with accents, a straight quote for a curly one, `EUR` for the euro sign
where it does not fit and `?` for anything without a plain letter.

A line break inside a value or a column name would start a new line, so it is
written as a space.

**Values longer than their column.** In a fixed-width file a value longer than
its column would push every column after it out of place, so **nothing is
written** and your file stays as it was. A window lists the values (and column
names, with the header on) with their row, column, length and the room there
is, up to 50 and how many more; **Copy list** copies them. **Cancel** writes
nothing; **Cut to fit** saves again with every answer you gave before, keeping
the first characters of every value that is too long. On the command line the
layout is `--fwf-widths`, `--fwf-no-header`, `--fwf-no-gap` and `--fwf-cut`;
over MCP `fwf_widths`, `fwf_header`, `fwf_gap` and `fwf_cut` on `convert` and
`write_table`.

**Timestamps that carry a timezone.** Parquet, Arrow IPC and ORC put the
timezone on the column *type*, not in the value, and Octa keeps it. A column
typed `Timestamp(us, "Europe/Brussels")` shows its values on the Brussels
clock, which is the zone the column header names, and follows the daylight
change (UTC+2 in June, UTC+1 in January). Saving converts back out of that
zone and writes the zone into the file again, so a read-and-save round trip
moves neither the clock nor the zone. A column with no zone on its type is
left exactly as it is - nothing shifts it into the machine's local time. Both
spellings the formats allow are read, an IANA name (`Europe/Brussels`) and a
fixed offset (`+02:00`); a zone string that parses as neither is shown in UTC
rather than guessed at.

DuckDB puts the zone somewhere else: a `TIMESTAMPTZ` is a UTC instant, and the
clock it is shown on comes from the connection's `TimeZone` setting, which
defaults to the machine's zone. Octa asks DuckDB for that setting and shows the
column on the same clock the DuckDB CLI would, naming the zone in the column
header. Typing into such a cell works on that clock as well, and the value is
written back with an explicit `+00:00` offset so the stored instant never
depends on which zone the connection happened to have applied at the time. A
plain `TIMESTAMP` has no zone and is never shifted. This covers DuckDB files,
Delta, Iceberg and Lance tables, large-file mode and the SQL panel's results, which
all read through DuckDB.

**What every new Excel file carries.** Four things go into every `.xlsx` Octa
writes as a whole (Save as, Export workbook, conversions), whatever the
formatting switch below says. **Dates** are written as
real Excel dates, so they sort and filter as dates rather than as text; a value
that will not parse falls back to text instead of failing the save. **Column
widths** come across as you set them on screen (a save with no view behind it,
from the command line, the assistant or batch convert, uses Excel's autofit
instead; a sheet over 500,000 rows is streamed to keep memory flat and keeps
Excel's default widths). The **header row is bold** and the data range gets an
**autofilter**. A cell holding a bare http:// or https:// address is written as
a **clickable link**, up to Excel's ceiling of 65,530 links per sheet, past
which the rest stay plain text because a file over the limit will not open at
all.

**Data-validation rules** cross over as real Excel validation, so the workbook
rejects bad input instead of only colouring it red in Octa. In range, Not empty
and Max length have Excel equivalents; Matches pattern and Unique do not, and
are skipped rather than approximated by a check that means something else.

Two more Excel switches, both off by default, sit under **Settings > Saving files >
Write options > Excel**. **Document properties** stamps the workbook with a
title (the file name) and Octa as the author; off because it writes the file
name into the file's own metadata, which travels with the file. **Write as an
Excel table** writes a real Excel table object instead of a plain range with a
filter row; off because a table style paints its own row banding, which fights
a conditional-format colour carried over from Octa.

**Formatting in Excel files.** Colour marks, conditional-formatting colours,
frozen columns and per-column number formats are display-only everywhere else,
but `.xlsx` can hold all four. Carrying them across is off by default; the
switch is **Settings > Saving files > Write options > Excel > Include formatting in
Excel files**. Saving a tab that carries any of the four to a new `.xlsx` asks once
anyway: **Include formatting**, or **Plain data** for the values alone. Tick **Do not
ask again** to store the answer as the Settings default. No other format,
`.ods` included, is affected. This travels one way: opening the saved workbook
back in Octa reads the values alone, so a round-trip loses the formatting.

Most conditional rules cross over as live Excel rules and keep working when you
edit the sheet there. Three kinds cannot, and are painted onto the cells
matching at save time instead, so their colours stay put when the cell changes
in Excel: ordering comparisons over text (Excel orders text by locale
collation, Octa by plain character order), case-sensitive equality or contains
rules (Excel's own are always case-insensitive), and every rule after the first
painted one (a live Excel rule always beats a cell's own fill regardless of
order, so painting the remainder is what keeps the file agreeing with the
screen). Excel takes an empty cell for 0, so where that would colour other
cells, as with less than 100, the rule is written as a formula that leaves
empty cells out. One accepted difference: a number stored as text equals the
number in Octa, but not in Excel.

**Auto-save.** Turn on **Settings > Saving files > Auto-save** and set an interval in
minutes (minimum 1). Every interval, Octa writes each open tab that has unsaved
changes and already lives as a file on disk. It is off by default. It never
interrupts you: tabs never saved to disk, cloud tabs whose connection does not allow writes,
and saves that would normally ask a question (a rounding format, a new `.xlsx`
carrying formatting, a time zone the file cannot hold, values a Parquet, Arrow
or ORC file would leave empty, or a database schema change) are skipped quietly. For an Excel sheet
whose rows or columns the workbook's cells cannot take, the status bar says why. When it writes something, the status bar
shows a brief "Auto-saved N files" note.
"#;

pub const SHORTCUTS_INTRO: &str = r#"# Shortcuts

Every action below can be rebound under **Help > Settings > Shortcuts**.
Unbound actions show `(none)`. The bindings shown are the current ones:

Click **Record** on a row and press the combination you want. While Octa is
waiting for that press, the keys do nothing else: recording Ctrl+S records
Ctrl+S, it does not save the file. Esc stops recording.

Two actions can never share a combination. If the one you press is already
taken, Octa says which action holds it and offers **Take it over**: the key
moves to the action you are recording and the previous owner is left unbound.
Nothing is written until you click Apply.
"#;

pub const SELECTION_STATS: &str = r#"# Selection Stats

Selecting more than one cell adds a pill to the status bar that
summarises the selection:

- For numeric cells: **Count**, **Sum**, **Avg**, **Min**, **Max**.
- For mixed or non-numeric selections: just **Count**.

Selection sources fall through in the same order the clipboard
uses: a multi-cell selection (Ctrl+Arrow) takes priority, then row
selections, then column selections. Single-cell selections fall
back to the existing Cell / Type info pill instead.
"#;

pub const TABLE_TOOLS: &str = r#"# Table Tools

A few quick utilities for reshaping and tidying the active table.

**Transpose** (**Analyse > Transpose**). Swaps rows and columns into a new tab:
the original column names become the first column, and each original row becomes
a column. Everything is shown as text. Limited to tables of at most 1000 rows,
since each row becomes a column.

**Compare rows** (**Analyse > Compare rows...**). Puts the rows
you picked side by side, one column each, so you can see where two records, or
ten, actually disagree. Either gesture picks them: select the rows (click a row
number, then Ctrl+click or Shift+click the others), or mark them (right-click a
row number > Mark, or Ctrl+M). The selection wins whenever it holds two or more
rows, so a stray click cannot replace a set of marks you built on purpose; with
fewer than two selected, the marks are used. The entry stays greyed out until
either gesture has picked two rows, because one row differs from nothing. The
result tab holds one row per original column, with a `differs` flag in front:

    column   differs  row 12   row 4711
    city     no       Aachen   Aachen
    amount   yes      12.50    13.10

Every field answers yes or no, so a blank cell never has to be read as "not
checked". Values are compared exactly as they are displayed, and only whole-row
marks pick a row: marked cells and marked columns are ignored.

**Random sample** (**Analyse > Random sample...**). Opens a new tab with a number
of rows you choose, picked at random from the active table. Handy for eyeballing
a fair cross-section of a big file without scrolling all of it. If you ask for
more rows than the table has, you get them all. On a database tab that holds
only part of its table, the database picks the rows: Exact or Fast (see
Analyses on Live Databases).

**Tidy up** (**Data > Tidy up...**). Cleans the current table in one undoable
step: trim stray spaces from cells and column titles, and optionally tidy the
column names to snake_case. A single Undo reverts the whole thing.

**Clickable links.** When a cell holds a web address (http/https), it is shown
as an underlined link. **Ctrl+click** opens it in your browser; a plain click
still selects the cell. Turn this off with **Settings > Table View > Clickable
web links**.

**File paths in cells.** When a cell's whole text is the path of a file or
folder on this computer, right-click it and choose **File**:

- **Open file** hands it to the app your system uses for that kind of file (a
  picture to the image viewer, a folder to the file manager).
- **Show in file manager** shows it in its folder, selected. On Linux that
  needs a file manager that offers the freedesktop interface for it (Files,
  Dolphin, Nemo, Thunar, Caja and others); with none, the folder opens.
- **Open file in new tab...** reads it into Octa, like any file you open.
- **Copy file path** puts the full path on the clipboard.

A path counts when it is absolute (`/data/report.pdf`, `C:\data\sales.csv`),
starts with `~/` or `file://`, or is a name relative to the folder of the file
the table came from: a CSV that lists `images/photo.png` finds the picture
beside it. A path in quotes, as Windows' **Copy as path** puts it, counts too.
The cell's whole text must be the path, so a sentence that mentions one or a
number such as `3.14` never counts, and a relative name in a table read from
cloud storage or a web address names no file. When the cell names no file, the
**File** entry is greyed and says so; when the file is missing, everything but
**Copy file path** is greyed. Each entry also has a shortcut, unbound until you
give it one under **Settings > Shortcuts**, that acts on the selected cell.
"#;
