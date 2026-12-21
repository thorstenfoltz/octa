# Editing

Octa is primarily a reader, but it has a real editor underneath:
inline cell editing, row and column structural changes, colour marks,
and full undo/redo for everything.

This page covers structural operations. For navigation and selection
within the Table view, see [Table view](table-view.md). For cell
formulas (`=A1+B1`), see [Formulas](formulas.md).

## Starting from nothing

**File → New table...** asks how many columns and rows to start with
(3 x 1 by default) and opens a blank, editable grid in a new tab, the way a
spreadsheet opens a blank sheet. Columns are named `col1`, `col2`, ...;
rename them, add rows or columns with the tools below, then **Save** to any
[writable format](saving.md). Type the counts; a value out of range turns
red and **Create** says why. Pasting data that needs more rows or columns
than the grid has makes it grow to fit (see
[Selection](table-view.md#selection)); rows and columns the paste does
not reach stay empty. Nothing exists on disk until you save. The
[`NewTable` shortcut](../reference/shortcuts.md#file-operations) is unbound
by default; give it a key under **Settings → Shortcuts**.

**File → New file...** opens an empty *text* tab instead: type or paste CSV,
JSON, Markdown or any text, then save it as a file.

The SQL panel can do the same from a statement: see
[CREATE TABLE opens a new tab](sql.md#create-table-opens-a-new-tab).

## Editing cells

Double-click any cell to start editing. The current text is selected
so typing replaces; click to position the cursor. **Tab** / **Enter**
confirm; **Escape** cancels.

You can also just type. Click a cell once and start typing: what you
type replaces the value. **Enter** stores it and moves to the cell
below, so a column of numbers is entered as `12` Enter `15` Enter `9`
Enter, without the mouse. **Enter** or **F2** on a selected cell opens
its current value for editing instead of replacing it. Typing reaches
the table after a click on it, so keys pressed while a dialog is in
front never land in a cell behind it.

Values are parsed based on the column's declared type:

| Column type          | Accepts                                                | Notes                                                                                      |
|----------------------|--------------------------------------------------------|--------------------------------------------------------------------------------------------|
| `Int64`, `Int32`, …  | Integer digits, with optional `-`                      | Trailing whitespace stripped. Non-numeric → null.                                          |
| `Float64`, `Float32` | Decimals, scientific notation                          | `1e10` parses; `nan`/`inf` parse to those values.                                          |
| `Boolean`            | `true`/`false` (case-insensitive), `1`/`0`, `yes`/`no` |                                                                                            |
| `Utf8`, `LargeUtf8`  | Any text                                               |                                                                                            |
| `Date32`             | ISO `YYYY-MM-DD` plus common dialects                  | See [Date Inference](../reference/date-inference.md)                                       |
| `Timestamp`          | ISO 8601 with time                                     |                                                                                            |
| `Binary`             | Per the active display mode                            | See [**Settings → Table View → Binary display mode**](../reference/settings.md#table-view) |

Edits are tracked in an **overlay**, so the underlying rows aren't
mutated until **File → Save** or **Edit → Discard all edits**. This
means undo can walk back through every edit and structural change
even after dozens of mutations.

## Inserting rows

- **Edit → Insert row** (or right-click → Insert row) adds a new
  empty row below the selected cell.
- The default shortcut is configurable under
  [**Settings → Shortcuts → InsertRowBelow**](../reference/settings.md#shortcuts).
- New rows get null values for every column. Edit individual cells
  to populate them.

For database-backed tabs (SQLite, DuckDB, GeoPackage), new rows are
flagged as INSERTs on save, so they'll be added to the underlying
table with auto-generated IDs where applicable (see
[Saving → Databases](saving.md#database-files-sqlite-duckdb-geopackage)).

## Inserting columns

**Columns → Insert column…** opens a dialog with three fields:

- **Name**: the new column's name. Must be unique.
- **Type**: pick from a dropdown (Int64, Float64, Utf8, Boolean,
  Date32, Timestamp, Binary, …).
- **Formula**: optional. An Excel-like expression
  (e.g. `=A1*1.5`, `=B1+C1`). Treated as a row-1 template and
  applied per-row.
- **Insert at position**: 0-indexed; 0 puts the new column at the
  far left, blank appends to the end.

See [Formulas](formulas.md) for the expression syntax.

For database tables, schema changes (adding / renaming / removing
columns) are **rejected on save**. Make schema edits in another tool
first and reload.

## Deleting rows

- Select a row by clicking its row number.
- **Edit → Delete row** (or right-click → Delete row).
- Multi-select with Ctrl/Shift to delete several at once. One Ctrl+Z
  brings them all back.

Deleted rows are remembered until save. For database-backed tabs,
they become DELETE statements in the diff-based save flow.

## Deleting columns

- Right-click a column header or a cell → **Delete column** deletes that
  column at once, without asking. **Ctrl+Z** brings it back.
- When several columns are selected (Ctrl- or Shift-click their headers)
  and you right-click one of them, the entry reads **Delete selected
  columns** and deletes them all. One **Ctrl+Z** brings them all back.
- **Columns → Delete columns...** opens a dialog where you tick several
  columns and confirm.

For databases, see the schema-change note above.

## Moving rows and columns

- **Edit → Move row up / Down** moves the selected row.
- **Columns → Move column left / Right** moves the selected column.
- Or drag the row number / column header directly with the mouse.

Reordering does not change the underlying data, just the display
order. For file formats with a fixed column order on disk (Parquet,
Arrow), Save persists the new order.

## Fill with a series

**Edit > Fill series...** (also on the cell right-click menu) fills the
selected cells of a column with a series. Select two or more cells in a
column (Ctrl+click or Ctrl+Arrow) or a whole column by its header first.
Rows the search or a column filter hides are skipped, and the cells are filled
in the order you see them.

The dialog guesses what you want from the first selected cells and lets you
change it:

| Fill with              | What happens                                                                                                                      |
|------------------------|-----------------------------------------------------------------------------------------------------------------------------------|
| Numbers                | Start plus a step. `1` and `3` in the first two cells give a step of 2. Negative and decimal steps work.                          |
| Numbers on an ID       | The digits at the end of an ID count on and keep their zeros: `INV-0998`, `INV-0999`, `INV-1000`. A counter cannot go below zero. |
| Dates                  | A step in days, weeks, workdays (Monday to Friday), months or years. Timestamps keep their time.                                  |
| Repeat the first cells | The first selected cells (the pattern length) repeat down the rest: `a b c a b c a`.                                              |

Two date rules worth knowing:

- **Months keep the day and stop at the month's end.** From 31 January a
  monthly step gives 29 February, then 31 March: each value counts from the
  start, so the day does not drift.
- **Workdays skip Saturday and Sunday.** From a Friday the next workday is the
  Monday. Public holidays are not known.

The dialog previews the first values before anything is written. **Fill**
writes them all as one step, so one **Ctrl+Z** reverts the whole fill. Each
value goes through the same path as a paste, so the column's type still
applies. On a database tab the filled cells become pending changes like any
other edit.

## Undo / Redo

[**Ctrl+Z**](../reference/shortcuts.md#editing) undoes;
[**Ctrl+Y**](../reference/shortcuts.md#editing) redoes. Both
stacks are bounded only by available memory.

Tracked:

- Cell edits.
- Row / column insertions, deletions, moves, bulk reorderings.
- Column type changes (**Change Type** submenu).
- Colour marks (Cell / Row / Column).

Not tracked:

- Column renames are applied directly, with no undo entry.
- View-mode changes (Table → Raw → Markdown).
- Sort / filter changes.
- Window-state changes (zoom, splitter positions).

The Edit menu displays the current shortcut next to **Undo** and
**Redo**; entries are greyed-out when the respective stack is empty.

## Read-only mode

**F8** ([`ToggleReadOnly`](../reference/shortcuts.md#view)) or **View ->
Read-only mode** toggles a read-only state that is independent of the view
mode. Every editing path short-circuits:

- Double-click on a cell doesn't enter edit mode.
- The [raw text editor](view-modes/raw-text.md) renders non-interactive.
- The [JSON and YAML tree](view-modes/json-and-yaml-tree.md) still unfolds and
  copies, but values, keys and new keys cannot be typed.
- The entries that change data are greyed out in the right-click menus and
  in the **Edit**, **Columns** and **Data** menus, with a line at the top
  saying the tab is read-only.
- Cut, paste, replace, dragging or renaming a column header, Undo and Redo
  do nothing.
- The [assistant](chatbot.md#editing-open-data) cannot write anything, whatever
  its profile allows, and a reply that may write stops when you switch this on.
- Sorting, filtering, searching, copying and [marks](colour-marking.md)
  still work: they change what you see, not the data.

Useful for poking around files without risking an accidental edit. The
status bar shows a `[Read-only]` pill while active. A one-shot notice explains
the mode the first time you toggle it; suppress it with
[**Settings -> Window -> Read-only mode notice**](../reference/settings.md#window).

Read-only is not saved, so it resets every time you launch Octa. A database
tab whose connection does not allow writes is read-only on its own, whatever
F8 says (see [Working with Databases](working-with-databases.md)).

## Find duplicates

**Data → Find duplicates…** (also <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>D</kbd>)
opens a modal that:

1. Lists every column with a checkbox. Tick the columns you want to
   use as the dedupe **key**. The Apply button is greyed until at
   least one column is selected.
2. Lets you pick what happens with the duplicates:
    - **Highlight rows in place (Orange mark)** marks every row whose key
      matches another row with an orange row mark in the active table.
      Use **Edit → Mark → Clear all marks** to remove them.
    - **Open duplicates in a new tab** clones the columns and just
      the duplicate rows into a fresh scratch tab. The source tab is
      untouched. The new tab has no source path so a Save prompts
      for one.
    - **Show only the duplicate rows** filters the active table down to
      the repeats, leaving the data alone. A removable chip appears above
      the table; one click on it shows every row again.
    - **Show only the rows that occur once** is the same filter inverted:
      the repeats are hidden and what is left appeared exactly once on the
      key columns.
    - **Drop duplicate rows** is the one mode that edits the table. Choose
      whether to **keep the first** or **keep the last** occurrence of each
      key; the rest are removed as a single undoable step (Ctrl+Z restores
      them all) and the status bar reports how many rows went. The radio
      button is greyed in read-only mode. <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>H</kbd>
      opens the dialog preset to this mode with every column ticked, so
      whole-row repeats are two keys away. The same engine is available as
      [`octa --dedupe`](../cli/dedupe.md) and the
      [`drop_duplicates`](../mcp/tools/drop_duplicates.md) MCP / assistant
      tool.
    - **Merge duplicate rows into one** keeps one row per group and fills
      each of its columns by a rule you pick per column, so nothing a
      repeat knew is lost. See [Merging duplicates](#merging-duplicates).

The two filter modes remember the **key columns**, not the row numbers
they resolved to, so the filter stays correct after you edit, insert or
delete rows. They are unavailable on a very large file, where the tab
holds one page of the file at a time and filtering happens in SQL; the
radio buttons say so on hover.

Highlight mode clears the previous run's orange row marks before it
paints, so a second run on different key columns does not leave the
first run's answer behind.

Two rows are duplicates when **every** checked column has the same
value. In a number column a number counts by its value, so `1`, `1.0`
and `1.00` are the same; in a text column the text has to match.

A row whose key only matches itself is **not** a duplicate. The
result always comes in pairs (or larger groups).

If no duplicates are found, the status bar reports that and nothing
else changes.

The dialog seeds its key from the currently selected column (or the
column of the selected cell), so the common one-column dedupe is two
keys away: <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>D</kbd> →
<kbd>Apply</kbd>.

### Merging duplicates

**Merge duplicate rows into one** turns each group of duplicates into
one row. Every column gets a rule, picked from a list beside its name;
empty cells are skipped, so a gap in one row is filled from another.

| Rule                         | What the merged row gets                                    | Columns                                   |
|------------------------------|-------------------------------------------------------------|-------------------------------------------|
| First filled value (default) | the first value that is not empty, from the top down        | any                                       |
| Last filled value            | the last value that is not empty                            | any                                       |
| From the newest row          | the value of the newest row that has one                    | any, needs **Newest by**                  |
| Most common value            | the value seen most often; on a tie, the one seen first     | any                                       |
| Largest                      | the largest number, the latest date or the longest time     | numbers, dates, times, durations          |
| Smallest                     | the smallest number, the earliest date or the shortest time | numbers, dates, times, durations          |
| Sum                          | all the numbers added up, exactly                           | numbers                                   |
| Longest text                 | the value with the most characters                          | any                                       |
| All different values         | every different value, joined with a comma                  | any; a number or date column becomes text |

**Newest by** names the date or number column that says which row is
the newest. **From the newest row** stays greyed until one is picked,
and a rule that does not fit a column is greyed in that column's list
with the reason on hover.

- Rows whose key cells are all empty are never merged: they say
  nothing about which record they are.
- The merge is one undo step. The status bar says how many rows
  became how many.
- The mode is greyed in read-only mode and on a very large file, where
  the tab holds one page of the file at a time.
- The merge is recorded in the tab's [recipe](recipes.md) by column
  names, so it replays on next month's file.
- The same merge runs as
  [`octa --dedupe FILE --dedupe-merge`](../cli/dedupe.md) and as
  `merge: true` on the [`drop_duplicates`](../mcp/tools/drop_duplicates.md)
  MCP / assistant tool.

For rows that are only *almost* the same, see
[Find near-duplicates](find-near-duplicates.md#merging-near-duplicates).

## Parse in new tab

Reinterprets a piece of the active table as a fresh file in a chosen
format. Handy when a cell holds JSON you want to explore as a tree, a
row is really a structured record you want to view as YAML, or the
whole table should be re saved as Markdown without overwriting the
original.

The flow runs the chosen payload through a `tempfile::NamedTempFile`
and the standard file open code path, so the new tab uses the same
reader the format would normally get on disk. The new tab opens with
no `source_path`, so **Save** prompts for a new location instead of
silently writing back to `/tmp`.

### Triggers

- **Right-click a cell → Parse in new tab…** is the fastest entry
  point and is what most workflows use.
- **Edit → Parse in new tab…** in the toolbar opens the same dialog
  for the current selection.

The dialog has no shortcut by default; it is menu and context only.

### Scopes

The dialog header shows the scope picked up from the current selection.
A scope decides what becomes the payload:

| Scope           | What gets serialised                                                                                                                                                                                                                                                                           |
|-----------------|------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| **Cell**        | A synthetic 1×1 table with the source column name as the header and the cell value as the only data row. If several cells are marked (Ctrl+click), the whole block is serialised instead: the bounding grid of the selected rows × columns, with any unselected cell in that block left blank. |
| **Row**         | A synthetic single row table whose headers are the full source column names and whose values are the row's cells, all as strings.                                                                                                                                                              |
| **Column**      | A synthetic single column table with the source column name as the header and every cell of that column as the data rows. With several columns selected, all of them are serialised together as a multi-column table.                                                                          |
| **Whole table** | The active table is serialised through the same format writer that **Save as** uses, so headers and types round trip exactly.                                                                                                                                                                  |

Synthetic cells are always typed as strings; let date inference or
manual type changes promote them after the parse if you want typed
columns.

### Formats

The dropdown lists the text style formats Octa can both produce and
re-read, in this order:

1. **JSON** (default, since the original motivation was unflattening
   JSON shaped cell payloads).
2. **JSON Lines**
3. **YAML**
4. **TOML**
5. **XML**
6. **CSV**
7. **TSV**
8. **Markdown**
9. **Plain Text**

Binary or schema strict formats (Parquet, Excel, HDF5, …) are
deliberately absent: rendering arbitrary cell content into them would
need binary bytes and would mostly produce noise.

**Plain Text** is the one mode that passes cells through verbatim with
no schema concept. The other modes go through a real serializer, so a
malformed Cell scope payload that does not parse as the chosen format
surfaces the parser error in the new tab's banner.

### CSV and TSV delimiter

Picking CSV or TSV reveals a one character **Delimiter** field
underneath the format dropdown. Defaults are `,` for CSV and a tab
character for TSV; switching between the two updates the field
automatically so the common case needs no thought.

### View mode on open

The new tab opens in the chosen format's default view mode:

- JSON / JSON Lines / YAML → JSON or YAML tree.
- Markdown → the Markdown preview / split view.
- CSV / TSV / TOML / XML → Table view.
- Plain Text → Raw view.

Use <kbd>F4</kbd> to cycle into a different view mode if the default is
not what you want.

### When to reach for this versus the JSON tree

Use the **JSON tree view** when the *whole file* is JSON or YAML and
you want to drill in or rename keys in place. Use **Parse in new
tab…** when JSON or YAML shaped text lives *inside* a cell, row, or
column of a tabular file and you want to lift it out into its own
tree without touching the source tab.

## Whitespace trimming on load

By default, Octa strips **leading and trailing whitespace** from every
string cell and column title when a file is opened. Interior
whitespace (spaces between words) is left untouched, so `"  a  b  "`
becomes `"a  b"`. This cleans up the common case of stray spaces that
sneak in from manual data entry or exports.

When trimming changes one or more columns, a dismissible banner appears
above the table listing which columns were affected, e.g.
*"Trimmed leading/trailing spaces in 2 column(s): name, city."*

Both behaviours are configurable under
[**Settings → Opening files**](../reference/settings.md#opening-files):

- **Trim whitespace on load** turns the trimming off entirely.
- **Warn on whitespace trim** keeps trimming but silences the banner.

Trimming runs before [date inference](../reference/date-inference.md),
so a value like `" 2024-01-02 "` is still recognised as a date. For
database-backed tables, the trimmed values become the save baseline, so
trimming alone never produces spurious `UPDATE`s on save.

## European number formats

A German or French export writes amounts as `1.234,56`, with a dot
grouping the thousands and a comma as the decimal mark. Octa recognises
both conventions on load and reads such columns as real numbers, so they
sort by size, sum in the status bar, chart, and take part in arithmetic
in the SQL panel.

The decision is made per column, never per cell, because a single value
can be genuinely undecidable: `1,234` is one thousand two hundred and
thirty four in a European file and one point two three four in an
English one.

- **Unambiguous columns are converted automatically.** A dismissible
  banner names them, e.g. *"Read 2 column(s) as numbers (1.234,56
  (European)): amount, tax."* **Okay** accepts the conversion,
  **Dismiss** puts the original text back.
- **Undecidable columns raise a small dialog** listing sample values and
  offering European, English or *Leave as text*. Nothing is converted
  until you answer.

A whole number written with a leading zero, such as the postcode `01067` or
the part number `0007`, is a code, not a number: its column stays text, so
the zeros survive a save or a conversion to Parquet or Excel. A lone `0` and
`0.5` are still numbers.

A file that states what each column holds keeps it: text in a Parquet, Arrow,
ORC, Avro, SQLite or DuckDB file stays text, so a version `1.10` there does not
become 1.1. So does a text cell of an Excel or ODS workbook, as Excel and
LibreOffice keep it: a column of numbers stored as text opens as text, dates
and times written as text too. Use [Change type](change-column-type.md) to
turn such a column into numbers or dates.

**Saving keeps the convention.** A CSV whose numbers were read the European
way is written back with decimal commas, so the spreadsheet program it came
from still reads them as numbers. **Save as** to a new CSV lets you choose,
see [Saving a CSV](saving.md#saving-a-csv).

The guard against false positives is the grouping rule: every group
after the first must be exactly three digits. That is why `31.12.2024`
is never read as the number 31122024; it stays a date.

Two related conventions are already handled elsewhere and need no
setting: semicolon-separated files are detected automatically (see
[Supported Formats](../getting-started/supported-formats.md)), and
`31.12.2024`-style dates are covered by
[date inference](../reference/date-inference.md).

On the command line and over MCP the same conversion happens, except
that undecidable columns are simply left as text, since there is nobody
to ask.

## Discard all edits

**Edit → Discard all edits** reverts every change since the file was
opened (or last saved). It clears the edit overlay, the structural
change flag, and the undo / redo stacks.

A confirmation dialog protects against misfires.

## Right-click context menu

Right-click any table region for context-aware actions:

| Click target  | Actions available                                                                                                                                                                                                                                                                                                                  |
|---------------|------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| Cell          | Copy / Cut / Paste, Copy as, [Fill series...](#fill-with-a-series), Mark, Insert / Delete / Move row, **Use as header row**, Rename / Insert / Delete / Move column, Sort A-Z / Z-A, Parse in new tab                                                                                                                              |
| Row number    | Copy / Cut / Paste row, Mark row, Insert / Delete / Move row, **Use as header row**                                                                                                                                                                                                                                                |
| Column header | Rename, Copy / Cut / Paste, Mark column, Sort A-Z / Z-A, Insert / Delete column, **Change Type** (String / Int64 / Float64 / Boolean / Date32 / Timestamp), Move column, Hide column, Copy column name(s), [Filter values...](filter-facets.md), [Value frequency...](value-frequency.md), Number format... (numeric columns only) |

On a cell whose text is the path of a file, **File** opens the file, shows it
in the file manager, reads it into a new tab or copies its path: see
[File paths in cells](table-view.md#file-paths-in-cells).

## Command line and MCP

The same job without the GUI:

- MCP: [`edit_table`](../mcp/tools/edit_table.md), [`find_duplicates`](../mcp/tools/find_duplicates.md)

## See also

- [Formulas](formulas.md) covers the `=A1+B1` syntax and the Insert
  Column formula field.
- [Date / Time calculation](date-time-calculation.md) derives a new
  column from dates, datetimes, or durations.
- [Colour Marking](colour-marking.md) highlights cells, rows, and
  columns.
- [Saving](saving.md) writes back to disk, with format-specific
  notes for databases.
- [Search & Filter](search-and-filter.md) includes Find & Replace
  via **Ctrl+H**.
