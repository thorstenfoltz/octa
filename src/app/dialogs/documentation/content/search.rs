//! Finding things: search and replace, plain-language filtering,
//! multi-search, column filters, bookmarks and flagged-cell navigation.
//!
//! One of six topic files split out of `content.rs`, which held all 77 section
//! bodies in a single 4,261-line, 192 KB file. Text moved verbatim; the parent
//! `content/mod.rs` re-exports every constant, so `documentation::sections()`
//! is untouched.
//!
//! ASCII only: egui's bundled font renders typographic punctuation as tofu.

pub const SEARCH: &str = r#"# Search & Replace

The toolbar search box matches rows in real time. Three modes (selectable in
the dropdown next to the box):

- **Plain**: case-insensitive substring.
- **Wildcard**: `*` matches any sequence, `?` matches one character.
- **Regex**: full regular expression syntax.

## Case, whole word, and scope

Three controls beside the search box refine matching:

- **Aa** toggles **case-sensitive** matching. Off (the default) matches
  regardless of capitalisation in every mode.
- **W** toggles **whole-word** matching, so `cat` matches the word "cat"
  but not "category" or "scatter".
- The **scope** dropdown limits the search to a single column or, by
  default, **All columns**. The dropdown always shows the current scope so
  you can see at a glance whether you are searching one column or the whole
  table.

These apply to the table filter and to the in-place highlight.

## Which rows the search covered

Octa does not always hold a whole file: a big one stops at the
initial-load row cap, and a live database tab holds one page. A search
over those rows is a search over a window, not over the file, so the
search bar says so in plain numbers ("Only 2,000,000 of 20,000,000 rows
are loaded.") and offers one button beside it:

- **Search whole file** for a Parquet, CSV/TSV or JSON file. The count
  comes from a query against the file where it lies, nothing extra is
  loaded, and the matching rows open in their own tab.
- **Count on the server** for a live database tab. The count runs on the
  server, and the matching rows open in their own tab.
- **Load all rows** for any other format, which cannot be searched
  without being read. The file is read again with the limit lifted; on a
  big file that costs time and memory.

The scan asks the same question the search box asked: same mode, same Aa
and whole-word toggles, same column scope. The button is disabled for a
regex or whole-word search on a live database, because a regular
expression means something different on each engine and some have none
at all; the hover says so.

The same note sits above any tab computed from a partly loaded table (a
Summary, a quality report, a correlation), and saving such a table asks
before it writes the loaded rows over the file.

## Search history

Recent search queries are remembered across sessions. When there is
history, a **Recent** dropdown appears beside the search box; pick an
entry to re-run it. How many queries are kept is set by **Search history
size** under **Settings -> Search & text views** (default 5; set it to 0 to
turn the history off). The list is stored in `state/search_history.json` in
Octa's config directory.

## Filter or highlight

A toggle button beside the search box switches how matches are shown:

- **Filter** (the default): non-matching rows are hidden, as before.
- **Highlight**: every row stays visible and the matched text is
  highlighted in place, inside each cell that holds it.

The default is set in **Settings > Search & text views > Search result
display**. The table view honours the toggle. Text and tree views (Jupyter notebooks, the JSON and YAML
trees, Markdown and the raw text editor) always highlight, because hiding free
text or collapsing tree nodes makes no sense there.

When matches are highlighted, the search bar shows a **count** (current / total)
and two buttons to step through matches. **Enter** jumps to the next match and
**Shift+Enter** to the previous one while the search box is focused; the view
scrolls the current match into view.

**Ctrl+F** focuses the search box from anywhere.

## Find & Replace

**Ctrl+H** (or **Search > Find & Replace**) opens the Find & Replace box over
the top right of the view, as in VS Code: the find field on top, the replace
field under it. The box has its own find text; the toolbar's search box only
ever searches, so a filter set there stays while you replace.

- Matches of the top field are found in any case and highlighted, the box
  counts them, **Enter** or `>` goes to the next one, **Shift+Enter** or `<`
  to the previous one.
- **Aa** matches capitalisation, **W** whole words only, **.\*** reads the
  text as a regular expression.
- The triangle on the left shows or hides the replace row.
- **Replace**, or **Enter** in the replace field, replaces the selected match
  and selects the next one. **All** replaces every match at once, as one step
  that a single Ctrl+Z takes back.

Both act on what you can see: the rows the filters leave, in every column but
a hidden one. Every match inside a cell is replaced, and a number stays a
number where the new text still reads as one. In a text view (Raw, Markdown,
the JSON and YAML trees) the box works on the text on screen. The replacement
goes in exactly as typed; only with **.\*** on do `$1`, `$2` insert what the
groups matched.

**Escape** or the `x` closes the box. In the SQL editor, Ctrl+F and Ctrl+H
open the same box over the editor (see **SQL View**).
"#;

pub const ASK_FILTER: &str = r#"# Ask: Filtering in Plain Language

The search bar has an **Ask** toggle. With it on, what you type is not
matched against the table: it is sent to a configured assistant, which
turns it into filters.

Turning Ask on retargets the search box: the search and its filter go,
the box takes focus, and its placeholder changes to "Ask a question, then
press Enter". While Ask is on, typing does not filter as you go, so a
half-written question never empties the table; nothing happens until you
press Enter.

The question stays after the answer, when you pick another assistant, and
when you switch Ask off and on again. The **x** beside it clears it, and
**Questions** lists what you asked before: picking one puts it back into
the box and sends nothing.

Type something like "revenue over 1000 in Germany" and press Enter. The
categorical part lands in the ordinary column filters, and comparisons
appear as removable chips above the table:

    From your question:   revenue greater than 1000  x     Clear all

Which assistant answers is always visible: the dropdown beside the toggle
names the profile that will run, and you can pick another. With no
profile configured, both controls are greyed out and the tooltip says to
set one up in Settings > Chat / Assistant first.

Nothing is hidden. Every condition lands as an ordinary, editable filter,
so a wrong interpretation can be corrected by hand rather than being a
mystery.

It is one request with no tools and no follow-up, so typing in the search
box can never turn into an autonomous session. A line above the table
shows who is asked and for how long, with **Cancel**. A reply that cannot
be understood, or names a column that does not exist, goes back to the
assistant once. If that fails too, nothing is applied and the line says
why, until you ask again.

The assistant gets the column names, their types, the row count and
today's date. No values, unless **Ask sends example values** is on under
**Settings > Chat / Assistant > Global options** (off by default).

Only filters and an optional sort come back. Adding columns or changing
data is the chat panel's job, not this one.
"#;

pub const MULTI_SEARCH: &str = r#"# Multi-search

The toolbar **Search** field searches one tab. **Multi-search** searches
many at once. Open it via **Search > Multi-search** or **F6**
(remappable): a panel at the bottom of the window with its own query box,
mode picker and scope.

## Scopes

- **All open tabs**: every loaded tab, at once, nothing to confirm.
- **Chosen places...**: databases, cloud folders and folders on this
  computer. Picking it opens a window where you tick them.

## Chosen places

Tick saved database connections (whole, or schema by schema), cloud
folders (with **Include subfolders** to go deeper) and folders on this
computer (**Add folder...**, each with its own subfolders box).

**Next** lists what the search will touch and how billed services
charge. Nothing runs until you press **Start**, every time. Hits arrive
while it runs, and **Cancel** keeps the hits found so far.

Databases that can search on their server do, and send back the first
1,000 matching rows of each table. SQLite, MongoDB, Cassandra,
Elasticsearch, OpenSearch, DynamoDB, Cosmos DB and Firestore cannot, so
Octa reads each table up to the row limit in Settings and searches it
itself. Files are read the same way; cloud files are downloaded first.

**Regex** cannot run on a database server, so the databases are greyed
in that mode.

## Jumping to results

Each hit reads

    <source>  row N  <column name>  <snippet>

Clicking it opens where it came from: a tab, a file, a cloud file (the
cursor lands on the cell when it has loaded) or a database table, which
opens with the search applied on the server.

## Limits

- At most 1,000 hits per table or file and 10,000 in all.
- Files larger than the multi-search file size limit (Settings >
  Performance) are skipped before they are read or downloaded.
- Everything not searched in full is listed under the hit count, with
  the reason.
"#;

pub const FILTER_FACETS: &str = r#"# Filter by Value (header funnel)

Every column header carries a small **funnel** just left of its sort
arrows. Clicking it opens a popup listing that column's most common
values with their counts, each with a checkbox: tick the ones to keep,
press Apply, done. Clicking the funnel again closes the popup.

This is a faster door onto the **Column Filter** dialog's state, not a
second kind of filter. It writes the same per-column allow-set, so the
filter chips, the filtered row count, the status bar and every export
of the filtered view behave exactly as they always did.
**Right-click a column header > Filter values...** opens this same popup.
**Columns > Filter by value or shape...** is the window version, with a
column picker and a Find field, for when you want more room.

## What the list shows

The 50 most common values, by count. Empty cells are listed too, as
**(empty)**. When the column has more distinct values than that, the popup adds a search box and a line saying how
many are not shown.

On a database tab that holds only part of its table, the list comes from
the database: the 50 most common values over the whole table, and the
search box searches every value there. A large-file tab does the same over
its whole file, in the background, and the ticked values filter every row of
the file (see Large Files).

**Search queries the whole column, not the 50 on screen.** A value
ranked nine hundredth is still findable by typing it. That full scan is
why the box only appears when it is needed: an ordinary open stays
cheap.

## All, None, Apply, Clear

- **All** / **None** tick or untick everything currently listed, so
  they follow the search box rather than ignoring it.
- **Apply** keeps only the ticked values.
- **Clear** removes this column's filter and shows every row again.

Two selections mean "no filter" rather than a filter. Ticking
**everything** would hide nothing while still lighting the header dot
and the chip, so it clears instead. Ticking **nothing** would hide
every row and leave you staring at an empty table, so it clears too.

## The funnel tells you the state

Grey means the column is unfiltered. Accent-coloured means the column
has a filter, the pointer is over it, or its popup is open. The small
accent dot beside the column name means the same thing and is still
there for columns too narrow to show the funnel.

## The chip row

Applying a filter adds a removable chip above the grid, in the same row
as the Ask-mode comparison chips and the duplicate-filter chip, so
everything narrowing the view sits in one place. One kept value reads
as the value; several read as a count. Each chip's x removes that one
filter, and **Clear all** removes every filter in the row.

## Partly loaded files

On a capped file the counts describe the rows that are loaded, not the
whole file, and the popup says so. A window count presented as a file
count is exactly the kind of quiet lie this app works to avoid.
"#;

pub const COLUMN_FILTER: &str = r#"# Column Filter

Excel-style per-column value-set filter. Pick any column, see its unique
values as checkboxes, uncheck the ones to hide. The **Values / Shapes**
switch lists the column's shapes instead (`D-80331` is `A-99999`): tick
shapes to keep every value that has them. Under it, **Words / Exact** says
whether a word is one letter (`Anna` is `Aa`) or every letter (`Aaaa`).

## Opening the dialog

- **Columns > Filter by value or shape...** in the toolbar.
- The default shortcut (remappable; check Settings > Shortcuts for the
  current binding) opens the same dialog.
- The status-bar **Filter** chip (visible when any column has an active
  filter) opens the dialog on the first filtered column.

For a column in view, the header **funnel** or **right-click the header >
Filter values...** opens the smaller popup version of the same filter.

## Using the dialog

- The top combo picks the column being filtered. Switching columns
  commits the in-progress checks to the previous column automatically,
  so multiple filters can be edited in one session.
- **Find** narrows the value list when a column has many unique values.
  Up to 5000 values are shown at a time; if more match, a hint tells you
  to narrow further with the search box.
- **Select all** and **Select none** operate on the currently visible
  (post-search) subset, not the whole list.
- **Apply** commits the draft. "All checked" means no filter on that
  column; "none checked" hides every row (see below).
- **Clear filter on this column** removes the column's filter entirely.
- **Cancel** discards the in-progress draft.

## Behaviour

- Column filters AND with each other: a row must satisfy every active
  column filter to remain visible.
- Column filters also AND with the toolbar text search.
- A small accent-coloured dot appears next to filtered column headers so
  active filters are visible at a glance.
- Filters live with the tab. Closing the tab discards them; they are
  not saved to disk.
- On a database tab that holds only part of its table, the search box
  (Plain and Wildcard), the value filters and the comparison filters run
  on the database over the whole table (see Analyses on Live Databases).
- On a large-file tab, the value list is counted over the whole file and
  the ticked values filter every row of it (see Large Files).
- "Select none + Apply" hides every row in the current view, just like
  unchecking every checkbox by hand. Use "Clear filter on this column"
  to remove the filter entirely.

## Saving filtered data

**File > Save as** writes only the **currently visible** rows when a
filter (text search or column filter) is active. The on-disk file is a
snapshot of the view; the in-memory table is left untouched so you can
keep working on the full dataset.

Regular **File > Save** always writes the **full table** back to the
source path. The visible filter does not change what Save writes; this
keeps the source file safe from accidental data loss while filters are
active.
"#;

pub const PROBLEM_NAV: &str = r#"# Jump to Flagged Cells

Validation violations and detected outliers are painted in the grid, which
is no help in a table with two hundred thousand rows.

- **F10** jumps to the next flagged cell.
- **Shift+F10** jumps to the previous one.

Both wrap around, and the status bar reports `Problem 3 of 27` as you go.
The two sets are treated as one list of "cells worth looking at", ordered
top to bottom then left to right.

Rows hidden by the current search or column filter are skipped, so the
counter always matches what is actually on screen. If nothing is flagged,
the status bar says so rather than moving the selection.

Both keys are remappable under Settings > Shortcuts (Navigation).
"#;

pub const FILTER_TO_MARKED: &str = r#"# Filter to Marked

**Data > Filter to marked** hides everything except what you have colour-marked,
so you can drill down to the rows and columns you care about. Choose the same
menu entry again (now labelled "Clear filter to marked") to restore the full
view.

## What stays

- **Marked rows** stay; unmarked rows are hidden.
- **Marked columns** stay; unmarked columns are hidden.
- **Marked cells** are handled per a setting (**Settings > Table View >
  Filter to marked: cells**): keep the cell's row (the default), keep its column, or keep both.

Filter to marked combines with the search box and column filters, exactly like
every other filter - they all apply together. Turning it off restores any
columns you had hidden manually beforehand.
"#;

pub const BOOKMARKS: &str = r#"# Bookmarks

Bookmarks are named jump points inside a table, handy for returning to the same
spots in a large file.

## Using bookmarks

- Select a cell (or a row), then add a bookmark to name it. You can do this from
  the toolbar **Bookmarks** dropdown (**Add bookmark...**), from **Data > Add
  bookmark...**, by right-clicking a cell and choosing **Add bookmark...**, or
  with the Ctrl+Alt+B shortcut.
- Pick a bookmark from the toolbar **Bookmarks** dropdown to jump straight to it.
- Use the small **x** next to a bookmark in that dropdown to delete it.

Bookmarks are session-only and fixed-position: they live while the tab is open
and point at a row/column position, so they do not follow later row inserts or
deletes.
"#;

pub const FIND_A_COMMAND: &str = r#"# Find a command

**Ctrl+K** opens a window that searches every command, from anywhere: the table,
a dialog, even the SQL editor. It is also **Search > Find a command...**. Type part
of a command's name and press **Enter** to run it, or click anywhere on its row.

- Every word you type has to appear, in any order: `piv`, `analyse piv` and
  `piv analyse` all find **Pivot / Unpivot...**.
- The menu a command lives in counts too, and so does its English name in any
  language. Case, accents and punctuation do not matter.
- Names that start with what you typed come first.
- A feature inside a dialog is listed under its own name, with the command that
  opens it beside it: `working days` finds **Working days between two dates** in
  **Date/Time calculation...**, `abc` finds **ABC class** in **Calculated
  column...**. Picking one opens that dialog. Every database engine is listed
  by its name as well (`mongodb`, `hana`, `snowflake`), beside **Settings**,
  where a connection to it is made.
- Every entry of the menus is listed, except **Recent files**. The choices of
  **Open as**, **Reopen as** and its **Character set** have a line each:
  `open as csv` finds **Open as: CSV**.

**Up** and **Down** move, **Enter** runs and **Escape** closes, while the search
field has focus. The window is a dialog like any other: drag it, resize it, and
use the buttons in its title bar to minimise, maximise or close it. A click
elsewhere leaves it open and hands the keys back to the rest of Octa; Ctrl+K
brings it back.

A picked command runs where you were before you pressed Ctrl+K, and a text field
having focus does not hold it back, as it would the command's shortcut. A command
that cannot run right now is greyed, and hovering it says why. The text editors'
caret commands are not listed.

Ctrl+K is taken before a text field sees it, so it never deletes text. Rebind it
under **Settings > Shortcuts > View**.
"#;
