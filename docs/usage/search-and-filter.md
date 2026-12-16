# Search & Filter

Octa's search filters the table in real time, so only rows containing
a match stay visible. The same field doubles as the entry point for
**Find & Replace**.

![Search toolbar](../assets/screenshots/search-toolbar.png)

## Quick start

1. Press **Ctrl+F**
   ([`FocusSearch`](../reference/shortcuts.md#search)), or click
   the search box in the toolbar.
2. Type. The table re-filters on every keystroke.
3. **Escape** clears the search.

The status bar shows the visible row count vs. the total, which is
handy for *"how many rows match `error`?"* without writing SQL.

## Search modes

A dropdown next to the search box switches between three modes:

=== "Plain"

    **Case-insensitive substring match**, the default. `foo` matches
    `Foo`, `bar foo baz`, `foobar`, etc.

    Plain mode is the fastest of the three. Use it for everyday
    "find rows containing this word" queries.

=== "Wildcard"

    `*` matches any sequence of characters (including empty), `?`
    matches exactly one character. Escape with `\*` and `\?` for
    literal asterisks / question marks.

    Examples:

    | Pattern          | Matches                                |
    |------------------|----------------------------------------|
    | `user_*`         | `user_id`, `user_name`, `user_2024_01` |
    | `report-????-Q1` | `report-2024-Q1`, `report-2025-Q1`     |
    | `*.log`          | anything ending in `.log`              |

=== "Regex"

    Full [regex crate](https://docs.rs/regex/) syntax. Case-sensitive
    unless you prefix with `(?i)`.

    Examples:

    | Pattern             | Matches                                     |
    |---------------------|---------------------------------------------|
    | `^foo`              | rows starting with `foo`                    |
    | `\d{4}-\d{2}-\d{2}` | ISO-formatted dates                         |
    | `(?i)error\|warn`   | rows containing `error` or `warn`, any case |

    Compilation happens once per keystroke; invalid patterns leave
    the table un-filtered and show a tooltip with the error.

The default mode is set under
[**Settings → Search & text views → Default search mode**](../reference/settings.md#search-text-views).

## Case, whole word, and scope

Three controls beside the search box refine how matching works. They
apply to both the filter and the in-place highlight.

- **Aa** toggles **case-sensitive** matching. When off (the default),
  matching ignores capitalisation in every mode; when on, `Foo` no
  longer matches `foo`.
- **W** toggles **whole-word** matching. The query is bounded by word
  boundaries, so `cat` matches the word "cat" but not "category" or
  "scatter".
- The **scope** dropdown limits the search to a single column, or
  **All columns** (the default). The dropdown's label always shows the
  current scope, so you can tell at a glance whether you are searching
  one column or the whole table.

## Search history

Recent queries are remembered across sessions. Once you have run a few
searches, a **Recent** dropdown appears beside the search box; pick an
entry to re-run that query. The number of queries kept is the
[**Search history size**](../reference/settings.md#search-text-views)
setting (default 5; `0` disables the history). The list lives in
`state/search_history.json` in the
[config directory](../reference/settings.md).

## Filter or highlight

A toggle button beside the search box controls how matches are shown:

- **Filter** (the default): rows that do not match are hidden, exactly as
  Octa has always behaved.
- **Highlight**: every row stays visible and the matched text is
  highlighted in place, inside each cell that holds it. Nothing is hidden.

Set the default under
[**Settings → Search & text views → Search result display**](../reference/settings.md#search-text-views);
the toggle overrides it for the current session.

The **table** view honours the toggle. The text and tree views always
highlight, regardless of the toggle, because hiding free text or collapsing
tree nodes is not meaningful there:

- Jupyter notebooks
- JSON and YAML trees
- Markdown (preview and editor)
- the raw text editor

This means the search box now works in those views too, where previously it
had no effect.

### Match count and navigation

When matches are highlighted, the search bar shows a count (`current / total`)
and two buttons to step through them. While the search box is focused:

- **Enter** jumps to the next match.
- **Shift+Enter** jumps to the previous match.

The view scrolls the current match into view and emphasises it. In a table the
current match cell is selected; in text views the cursor moves to it; in trees
and notebooks the relevant node or cell scrolls into view.

## What the search matches against

Every column's textual value, joined into one string per row. This
means:

- Numeric columns search against their displayed form (`42` matches
  `"42"`).
- Date columns search against the ISO display (`2024-01-15`); see
  [Date Inference](../reference/date-inference.md) for how text
  formats get promoted.
- Boolean columns search against `"true"` / `"false"`.
- Binary columns search against whichever display mode is active
  (Hex / Binary / UTF-8; configured under
  [**Settings → Table View**](../reference/settings.md#table-view)).

### Which rows the search covered

Octa does not always hold a whole file. A big file stops at the
[initial-load row cap](large-files.md), a live database tab holds one
page, and a search over those rows is a search over a window, not over
the file.

When that is the case the search bar says so in plain numbers, for
example `Only 2,000,000 of 20,000,000 rows are loaded.`, and offers one
button beside it:

- **Search whole file** for a Parquet, CSV/TSV or JSON file. The count
  comes from a query against the file where it lies, so nothing extra is
  loaded, and the matching rows open in their own tab.
- **Count on the server** for a tab from a
  [live database connection](database-connections.md). The count runs on
  the server, which is the only place that knows it, and the matching
  rows open in their own tab.
- **Load all rows** for any other format, which cannot be searched
  without being read. The file is read again with the row limit lifted;
  on a big file that costs time and memory, and the button says so.

The scan asks the **same question the search box asked**: the same mode,
the same `Aa` and whole-word toggles, the same column scope. A count that
quietly downgraded a regex search to a substring match would be a count
for a different question, reported in the same words.

That is also why the button is sometimes **disabled**. A regex or
whole-word search cannot be handed to a live database, because a regular
expression means something different on each engine and some have none at
all; the hover says so. Switch to a plain search to count on the server.

The same note appears above any tab computed from a partly loaded table
(a Summary, a quality report, a correlation and so on), and
[saving](saving.md) such a table asks before overwriting the file.

For column-scoped value filtering, see the
[Column Filter](#column-filter) section below. For typed range or
expression filtering, use the [SQL panel](sql.md):
`SELECT * FROM data WHERE col >= 42` is column-aware in a way the
toolbar text filter isn't.

## Find & Replace

**Ctrl+H**
([`ToggleFindReplace`](../reference/shortcuts.md#search)) or
**Search > Find & Replace** opens the Find & Replace box over the top right
of the view, laid out as in VS Code: the find field on top, the replace field
under it. The box has its own find text. The toolbar's search box is a
separate thing and only ever searches, so a filter set there keeps the rows
it shows while you replace in them.

- Type what to find in the top field. Matches are found in any case unless
  **Aa** is on, and highlighted (in the table, the matched text inside its
  cell). The box counts them (`2 / 5`), and **Enter** or `>` goes to the next
  one, **Shift+Enter** or `<` to the previous one, while the keyboard stays
  in the field.
- **Aa** matches capitalisation, **W** whole words only, and **.\*** reads
  the text as a regular expression.
- The small triangle on the left shows or hides the replace row.
- **Replace**, or **Enter** in the replace field, replaces the selected match
  and selects the one after it. With no match selected, it takes the first
  match after the selected cell. Pressing Enter again replaces match after
  match.
- **All** replaces every match at once, as one step: a single **Ctrl+Z**
  takes it all back.

Both act on what you can see: the rows the filters leave, in every column but
a hidden one. Every match inside a cell is replaced, not just the first one,
and a cell keeps its type where the new text still reads as one, so a number
stays a number.

In a text view (Raw, Markdown, the JSON and YAML trees) the box works on the
text on screen. **Replace** replaces the current match, the one the count
points at, and **All** every match in the document. A replacement that would
leave a JSON or YAML tree unreadable is refused, and nothing changes.

The replacement goes in exactly as typed. Only with **.\*** on do `$1`, `$2`
(or `${name}`) insert what the groups matched; otherwise `$5` is five
dollars. On a read-only tab the Replace and All buttons are greyed out.

**Escape** or the `x` closes the box, and the toolbar search's own highlight
comes back.

In the SQL editor, **Ctrl+F** and **Ctrl+H** open the same box over the
editor: see [SQL](sql.md#finding-and-replacing).

!!! note "Filtered vs. all rows"

    **All** only touches rows the filters leave visible. To replace across
    the whole table, clear the column filters first.

## Find duplicates

**Data -> Find duplicates...** (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>D</kbd>)
finds rows that repeat on the columns you tick, then highlights them, opens
them in a new tab, filters the table to them (or to the rows that occur once)
or drops them. It is described on the
[Editing page](editing.md#find-duplicates).

## Column Filter

Excel-style per-column value-set filter. Pick any column, see its
unique values as checkboxes, uncheck the ones to hide. A **Find** field
narrows a long list. Multiple columns can be filtered at once; column
filters AND with each other and with the text search above.

The **Values / Shapes** switch at the top lists the column's
[shapes](value-shapes.md) instead (`D-80331` is `A-99999`): tick the
shapes to keep, and every value with those shapes stays. It is the same
switch as in the header funnel.

![Column Filter dialog](../assets/screenshots/column-filter-dialog.png)

### Ways to open it

1. **Columns → Filter by value or shape...** in the toolbar.
2. The
   [**Filter by value or shape...** shortcut](../reference/shortcuts.md)
   (default **Ctrl+Shift+F**, remappable).

For one column you already have in view, the **funnel** in its header
(or **right-click the header → Filter values...**) opens the
[value filter popup](filter-facets.md) instead. It writes the same
filter, Shapes included; the window adds the column picker and the
**Find** field.

Each filtered column also gets a removable chip above the grid, in the
same row as the Ask-mode comparison chips and the duplicate-filter chip:
see [The filter chip row](#the-filter-chip-row).

A status-bar **Filter** chip also appears whenever at least one
column has an active filter; clicking it opens the dialog on the
first filtered column.

### The filter chip row

Everything currently narrowing the view is listed in one wrapped row
above the grid, so "why am I only seeing twelve rows?" has a single
place to look:

- **Comparison filters** from the search bar's Ask mode, under the
  heading *From your question:* so their origin is obvious.
- **The duplicate filter**, as *Duplicates only* or *Unique rows only*.
- **One chip per filtered column**. A column keeping a single value
  reads as `city: Aachen`; a column keeping several reads as a count
  (`year: 2 values`), because a chip that lists fifteen values is not a
  chip any more.

Every chip has an `x` that removes that one filter. When more than one
chip is present, a **Clear all** button removes every filter in the row
at once. The chips are ordered by column, so the row does not reshuffle
itself as you work.

### Using the dialog

- The top combo picks the column being edited. Switching columns
  commits the in-progress draft to the previous column automatically,
  so you can chain edits without re-opening the dialog.
- **Find** narrows the value list when a column has many unique
  values. Up to 5000 values render at once; a footer hint tells you
  how many more are hidden.
- **Select all** / **Select none** operate on the currently visible
  subset (post-search), not the whole list.
- **Apply** commits the draft. "All checked" and "none checked" are
  both interpreted as "no filter on this column".
- **Clear filter on this column** removes the column's filter
  entirely.
- **Cancel** discards the in-progress draft.

### How filters interact

- Filtered columns get a small accent-colored dot next to the column
  name in the header.
- Filters live with the tab. Closing the tab discards them; they are
  not saved to disk.

On a database tab that holds only part of its table, the search box (Plain
and Wildcard), the value filters and the comparison filters run on the
database over the whole table; see
[Analyses on live databases](analyses-on-live-databases.md#sorting-filtering-and-sampling).
On a [large-file](large-files.md#what-the-tab-looks-like) tab the search
box and the column filters run over the whole file the same way, and the
value lists count the whole file.

!!! note "Select none"

    Unchecking every value with **Select none** + **Apply** hides
    every row in that column. Use **Clear filter on this column** to
    remove the filter entirely.

### Saving filtered data

When a filter is active, **File → Save as** writes only the
**currently visible** rows. The output file is a one-shot snapshot of
the view; the in-memory table keeps the full dataset so you can keep
working with it. The status bar message confirms the export:
*"Exported N filtered rows to {file}"*.

Regular **File → Save** always writes the full table back to the
source path, ignoring active filters. This keeps the source file safe
from accidental data loss while you have filters on.

## Multi-search

The toolbar **Search** field searches one tab. **Search -> Multi-search**
(default <kbd>F6</kbd>, remappable) opens a docked panel at the bottom of the
window that searches many at once. It has its own query box, mode picker and
scope:

| Scope                | What gets searched                                                                      |
|----------------------|-----------------------------------------------------------------------------------------|
| **All open tabs**    | Every loaded tab, at once, with nothing to confirm.                                     |
| **Chosen places...** | Databases, cloud folders and folders on this computer that you tick, after you confirm. |

![Multi-search panel](../assets/screenshots/multi-search-panel.png){ .screenshot-placeholder }

### Searching open tabs

Type a query, pick Plain, Wildcard or Regex (the same modes as the main search
bar) and press <kbd>Enter</kbd> or **Search**. Every cell that matches is
listed as

```
<source> | row N | <column name> - <snippet>
```

Clicking a hit switches to that tab and puts the cursor on the cell. For lazy
formats (Parquet, CSV) only the rows loaded so far are searched.

### Searching chosen places

Pick **Chosen places...** as the scope and a window opens where you tick what
to search:

- **Databases**: your saved connections, whole or schema by schema, as in the
  [Database overview](database-overview.md#where-to-look).
- **Cloud folders**: each saved cloud connection and the folders at its top
  level. Tick **Include subfolders** to search everything below the ticked
  folders too.
- **Folders on this computer**: **Add folder...** picks one; each has its own
  **Include subfolders** box. Hidden files and folders are passed over.

**Next** lists what the search will touch: tables per connection, files and
bytes to download per folder, databases that cannot search on their server,
and how each billed service there charges. Nothing runs until you press
**Start**, every time. Hits arrive in the panel while the search runs;
**Cancel** stops it, and the hits found so far stay. Pressing **Search** again
opens the window with the same places ticked.

How each place is searched:

- **Databases that search on their server** (PostgreSQL, MySQL, DuckDB, SQL
  Server, Snowflake and the other SQL engines) run the same search a database
  tab runs and send back the first 1,000 matching rows of each table. A hit's
  row number counts within those matching rows.
- **SQLite, MongoDB, Cassandra, Elasticsearch, OpenSearch, DynamoDB, Cosmos DB
  and Firestore** cannot, so Octa reads each table up to the row limit in
  Settings (all of it with **Unlimited**) and searches the rows itself.
  DynamoDB, Cosmos DB and Firestore charge for every read.
- **Files** Octa can open are read the same way, every table of a file that
  holds several. Cloud files are downloaded first, several at once. Files
  larger than the multi-search file size limit are skipped before they are
  downloaded.

A regular expression cannot run on a database server, so in **Regex** mode
the databases are greyed with that reason.

Clicking a hit opens where it came from: a database hit opens the table as a
database tab with the search applied there; a file or cloud hit opens the file
and puts the cursor on the cell, also when the file loads in the background.

### Limits and notes

- At most **1,000** hits per table or file and **10,000** in all; the panel
  says when the cap was reached, and the places not reached are listed.
- Everything not searched in full is listed under the hit count, folded into
  one line that opens to the reasons: a table read only in part ("Only the
  first 2,000,000 of 5,400,000 rows of ... were searched"), a file too large,
  a place that could not be read, with the full error.

The command line has the same search as
[`--search`](../cli/search.md), and agents have
[`search_sources`](../mcp/tools/search_sources.md).

## Clearing the search

Three ways:

- Click the **×** in the search box.
- Press **Escape** while the search box is focused.
- Clear all text manually.

The full-row count returns to its un-filtered value in the status
bar.

## Ask: filtering in plain language

The search bar has an **Ask** toggle. With it on, what you type is not
matched against the table; it is sent to a configured
[assistant](chatbot.md), which turns it into filters.

Turning **Ask** on retargets the search box: the search and its filter go, the
box takes focus, and its placeholder changes to *Ask a question, then press
Enter*. The profile that will answer appears beside the toggle.

```text
[ Ask a question, then press Enter ] [x] [Aa] [W] [All columns v] [Ask*] [My model v] [Questions]
```

The question has a place of its own. It stays after the answer, when you pick
another assistant, and when you switch **Ask** off and on again. The **x** beside
it clears it, and **Questions** lists what you asked before (see
[Ask in the SQL panel](sql.md#ask) for both).

While Ask is on, typing does **not** filter as you go, so a half-written
question never empties the table. Nothing happens until you press Enter.

Typing *revenue over 1000 in Germany* and pressing Enter applies a
comparison filter on `revenue` and a value filter on `country`, and the
comparison appears as a removable chip above the table:

```text
From your question:   revenue greater than 1000  x     Clear all
```

Two things are deliberate here:

- **Which assistant answers is always visible.** The dropdown beside the
  toggle names the profile that will run, and you can pick another. With
  no profile configured, both controls are greyed out and their tooltip
  says to set one up in **Settings → Chat / Assistant** first.
- **Nothing is hidden.** Categorical conditions land in the ordinary
  column filters and comparisons land in the chip row, so you can edit
  or delete any of them by hand. A wrong interpretation is repairable
  rather than mysterious.

It is a single request with no tools and no follow-up conversation, so
typing in the search box can never turn into an autonomous session. A line
above the table shows who is asked and for how long, with **Cancel**. If
the reply cannot be understood, or names a column that does not exist, the
assistant is told once and may correct itself. If that fails too, **nothing is
applied** and the line says why, until you ask again; a half-understood
sentence must not half-filter the table.

The assistant gets the column names, their types, the row count and today's
date. No values, unless **Ask sends example values** is on in
**Settings > Chat / Assistant > Global options** (off by default).

Only filters and an optional sort come back. The assistant cannot add
columns or change data from here; that is what the
[chat panel](chatbot.md) is for.

The SQL panel has a sibling **Ask** box that writes a query instead of a
filter, under the same one-request rule. See
[Ask in the SQL panel](sql.md#ask).

## Command line and MCP

The same job without the GUI:

- MCP: [`search`](../mcp/tools/search.md), [`grep_files`](../mcp/tools/grep_files.md)

## See also

- [SQL panel](sql.md) offers column- and type-aware
  filtering via DuckDB.
- [Settings reference](../reference/settings.md#search-text-views) lets
  you pick a default search mode that survives across sessions.
- [Find duplicates](editing.md#find-duplicates) on the Editing page
  is the full reference for the duplicate finder summarised above.
