//! The view modes and the special readers: compare, chart, map, record,
//! SQL, EPUB, archives, large files, compressed files and datasets.
//!
//! One of six topic files split out of `content.rs`, which held all 77 section
//! bodies in a single 4,261-line, 192 KB file. Text moved verbatim; the parent
//! `content/mod.rs` re-exports every constant, so `documentation::sections()`
//! is untouched.
//!
//! ASCII only: egui's bundled font renders typographic punctuation as tofu.

pub const VIEW_MODES: &str = r#"# View Modes

Switch via the **View** menu. Only modes applicable to the current file are
enabled.

- **Table view** (default): structured tabular display with sorting,
  filtering, and editing.
- **Raw text**: shows the file content as plain text. For CSV/TSV the toolbar
  exposes Quote / Escape / Delimiter combos and an **Align Columns** toggle
  with per-column colouring. For JSON it exposes a **Format JSON** toggle that
  breaks a minified file into indented lines: only the whitespace between
  tokens changes, so numbers keep their exact digits, text keeps its escapes
  and the keys stay in file order. It is a way of reading the file rather than
  an edit of it, so the tab is not marked changed and un-ticking puts the
  on-disk text back. Syntect-based syntax highlighting kicks in for
  source-code extensions (Python, Rust, shell, Terraform, ...) and also for
  JSON, YAML, XML and TOML files; the size cap is configurable under
  **Settings -> Performance**. Dragging a selection to the edge of the view
  keeps scrolling, so a selection can run past the lines on screen (the
  Markdown and SQL editors do the same). A **Wrap lines** tick box folds
  long lines at the edge of the pane instead of scrolling sideways to
  them. It is off by default and folds anywhere, not only at spaces,
  which is what reaches a minified line or a field holding a whole
  stringified JSON blob (Format JSON cannot break such a value: a real
  newline inside a JSON string would corrupt the document). It is
  unavailable while Align Columns is on, because folding a padded row
  destroys the alignment.
- **Several carets** (Raw, Markdown Edit and the SQL editor), like in VS
  Code: **Alt+click** adds a caret (on a caret, takes it away),
  **Shift+Alt+Down / Up** adds one on the line below or above in the same
  column, and **Shift+Alt+I** puts one at the end of every marked line.
  Typing, Backspace, Delete, Enter, Tab, the arrows,
  Home and End then act at every caret. A paste with exactly one line per
  caret gives each caret its own line; any other paste goes in whole at each.
  **Esc**, a plain click, Undo or any other key (a word jump, Shift+arrow)
  goes back to one caret. These are the defaults: the keys can be changed
  under **Settings -> Shortcuts -> Text editors**, and the click under
  **Settings -> Search & text views -> Add a caret with** (Alt+click,
  Ctrl+click or Off). Where Alt+click moves the window (some Linux
  desktops), pick Ctrl+click or use the keys.
- **Markdown view**: rendered markdown for `.md` files. Files open in
  **Preview** mode by default (rendered output only). A toolbar toggle
  switches between Preview / Split / Edit. Split places a TextEdit beside the
  preview for live editing. Links in the preview open in your system browser.
  The preview follows the app's body text size, so the **Font size** setting
  and Ctrl+Plus / Ctrl+Minus zoom scale the rendered document too, and it
  uses the whole width of its pane, so tables spread out as the window grows.
  A fenced code block marked `mermaid` is drawn as its diagram (flowchart,
  sequence, class, state, entity relationship, Gantt, pie), in light or dark
  colours to match the theme, inside Octa and without a browser. A block that
  cannot be drawn stays a code block with a line saying so. Export to PDF
  prints a diagram's text, not its picture.
  **File > Export to PDF...** prints the document as the preview shows it.
- **Notebook view**: a Jupyter notebook cell by cell. Code cells are editable
  and highlighted as Python; Markdown cells show their source. Outputs sit
  beneath or beside each code cell (Settings, **Notebook output**):
  text, and pictures (PNG, JPEG, GIF, WebP, SVG) at their own size on a
  white background. Hover a picture for the text the notebook keeps with
  it; click it to open it in the binary viewer, to see it full size, save
  it or open it in another program. HTML outputs show as their plain text.
  A notebook has no Table view: being JSON, it offers the JSON tree and the
  Raw view instead, and cells are added or deleted in the Raw view. An edit in
  one shows in the others without a save. The command line and MCP tools read
  it as a table, where a picture with no text reads as `[image/png 640x480]`.
- **JSON tree** / **YAML tree**: collapsible tree view for JSON / JSONL /
  YAML, and for Jupyter notebooks, which are JSON. Keys are renamable, values editable, and you can add keys to objects
  in place. A text stays a text whatever you type, so a postcode keeps its
  leading zero; any other value, and an empty text, takes the type of what
  you type. To turn one text into a number, change it in the Raw view or
  empty it first; for a whole column, use **Change type** in the Table view.
  In a YAML file every text keeps its quotes as the file had them, so
  `'NO'` stays quoted and `become: yes` stays bare, and a text you change
  into a word older YAML readers take for another type (`no`, `12:30`) is
  quoted. An edit here writes the whole YAML document again, so comments,
  anchors and tags are not kept. Edit such a file in the Raw view.
  A field whose *string* holds a whole JSON document gets a
  small `[+]`: click it to unfold that string into a tree of its own,
  keys and all, with every level opened. Display only, so the value
  itself is untouched and the unfolded rows cannot be edited, but they do
  take part in search. In read-only mode (**F8**) nothing in the tree can
  be edited.
- **Graph**: the same JSON / YAML document as boxes joined by lines. Every
  object and list is a box, every entry a row in it. Click a row such as
  `{} (3 keys)` to open or fold its box; the tree has the same things open.
  A box shows up to 50 entries (**Settings -> Performance -> Graph view:
  entries per box**), and a click on its last row, such as `+950`, shows
  more. The wheel zooms at the pointer, and so do Ctrl + wheel and a pinch;
  `-`, the percentage (back to 100%) and `+` zoom too, and the window's own
  zoom (status bar, Ctrl+Plus) makes the graph bigger with the rest. Drag
  empty space to move the picture. **Fit to window** shows everything that
  is open. **Zoom to area**, or Ctrl while you drag, draws a rectangle and
  zooms in until it fills the view.
  Drag a box to move it, and the boxes it opens move along; hold Shift to
  move it alone. **Reset layout** puts every box back where Octa placed it.
  Right-click a box for **Show only this branch** (that box and the boxes it
  opens) or **Hide this branch** (click its row to bring it back);
  **Show everything** undoes both.
  Double-click a value or a key to change it: Enter keeps the change, Escape
  drops it. Types follow the same rule as in the tree. Search steps through
  the rows that are shown. **Export PDF / PNG / SVG** saves what the graph
  shows, also what lies outside the window, so a branch shown alone exports
  alone; a large picture is written in the background. New keys are added in
  the tree.
- **EPUB reader**: chapter-by-chapter reading view for `.epub` files. See
  the **EPUB reader** section for details.
- **Map view**: slippy-map view for `.geojson` files. See the **Map view**
  section for details.
- **Compare View**: side-by-side comparison of two files. See the
  **Compare View** section for details.

The **Cycle view mode** shortcut (default **F4**, remappable) advances through
the modes available for the current tab. **F8** toggles a session-only
read-only mode that disables every editing path while still allowing copy
and Save-As. The entries that change data are greyed out in the right-click
menus and in the Edit, Columns and Data menus, and cut, paste, replace,
header drags and renames, Undo and Redo do nothing, and the assistant cannot
write anything, whatever its profile allows. Sorting, filtering,
searching and colour marks still work: they change what you see, not the
data.

## Default view per file type

Some files open in a non-Table view that suits them better: a `.json`
file opens in the JSON tree, a `.yml` / `.yaml` file in Raw Text, and a
`.ipynb` notebook in the Notebook view. You can always switch to another mode from the View menu; this
just picks a sensible starting point. JSONL and every other format
still open in Table view.

## Unsaved changes in every view

Switching views never needs a save. Change a cell in the Table view, then
switch to Raw text, the JSON or YAML tree, the graph, Markdown or the Compare
text diff:
the text shows the table the way **Save** would write it. Change the text
instead and switch back: Table, Record, Chart, Timeline and Map all read the
edited text. Closing the tab without saving still drops the changes.

Save writes whichever side you changed last: the text exactly as you typed
it, or the table through the format's writer. The text view shows the table
the way Save writes it, so it can differ from your file in more places than
your change (JSON indentation, YAML comments). A save would change those too.

Two cases stop a switch, with the reason in a banner: text that no longer
reads as the file's format (you stay in the text view to fix or undo it), and
a file only partly loaded as a table, where the text holds the whole file and
the table only its first rows. Save first, then switch.

## Open as... (a file with a misleading extension)

Which views a file offers depends on how it was parsed, and Octa parses it
by extension. A `.log` file that actually contains JSON is read as plain
text, so the JSON tree is not on offer.

Two entries fix that, depending on whether the file is open yet:

- **File > Open as...** for a file you have not opened. Pick the format,
  then pick one or more files. The file dialog is deliberately unfiltered
  (every file is shown), since these are exactly the files whose extension
  Octa would otherwise route somewhere unhelpful. Each opens in its own tab.
- **View > Reopen as** for the file already in the current tab, which is
  re-read in place.

Both offer JSON, JSON Lines, CSV, TSV, YAML, TOML, XML, Markdown, and Plain
text. Pick JSON for that `.log` and it parses as JSON, tree view and all,
exactly as if the file had been named `.json`. Log files holding one JSON
object per line want **JSON Lines** instead. A `.json` file with one object
per line needs no choice: Octa opens it as JSON Lines and saves it that way
again.

Nothing on disk is renamed or rewritten: this only changes how Octa reads
the file. Reopening re-reads from disk, so unsaved edits in that tab are
discarded. If the content does not parse as the chosen format, the tab is
left as it was and the status bar reports the error.
"#;

pub const COMPARE_VIEW: &str = r#"# Compare View

Compare two files side-by-side. Triggered in four ways:

- **View -> Compare with...**: opens a file picker; the active tab is the
  left side, the picked file is the right.
- **View -> Compare with git version...**: compare the current file (with
  any uncommitted changes) against a committed version from git. Opens a
  small dialog defaulting to **HEAD** (the last commit) with a dropdown of
  recent commits that touched the file, so you can pick any older revision.
  The dialog also has **Open in new tab**, which loads that past version on
  its own instead of comparing. Works for any tracked file, text or binary
  (the committed bytes are read straight from git). Requires the file to be
  saved inside a git repository; otherwise a status message says so.
- **Right-click a tab -> Compare with active tab**.
- The **Compare selected tabs** shortcut (default **F9**, remappable) when
  exactly one tab is **Ctrl-clicked** as the right side.

Four sub-modes toggle in the Compare toolbar:

- **Text Diff**: git-style line-by-line diff of the raw text content,
  rendered with `+` / `-` / `~` markers. Has a 500 ms timeout against
  pathologically slow inputs.
- **Row Hash Diff**: hash the user-picked columns per row (BLAKE3, fast
  and stable). Rows bucket into **Left-only**, **Right-only**, **Shared**.
  Each bucket is expandable and shows the actual cell content (capped at
  50 rows displayed per bucket). With no columns picked, every column is
  hashed; only the first 8 columns are shown to keep rendering snappy.
- **Ordered**: positional row-by-row comparison. Row 1 on the left is
  compared with row 1 on the right, row 2 with row 2, and so on, naming
  exactly which columns differ in each row. Rows past the end of the
  shorter table are reported as only-on-one-side. Use this when both
  files are in the same order and you want a cell-level diff.
- **Join (by key)**: match rows by one or more **key columns** you tick
  (e.g. an ID column), then report which rows were added, which were
  removed, and which changed - listing the changed columns for each pair.
  The same key column name must exist on both sides. Columns are matched
  by name, so their order may differ: each right-hand row shows its values
  under the headings of the same name. This is the "same record, what
  changed?" comparison, regardless of row order.

The Ordered and Join modes share the exact logic used by the command-line
`octa --diff` and the assistant's diff tool, so all three agree. Their
result is shown as one table: a **status** column, a **changed_columns**
column, and the data columns. The status names the sides by their tab
names: a changed pair is one row named after each tab, a one-sided row
reads `only in` and the tab's name (the right one gets ` (2)` when both
share a name). The command line and the assistant keep the fixed values
`changed_a`, `changed_b`, `only_in_a`, `only_in_b`. Cross-format comparison
works throughout because only the textual representation of each cell is
compared. A date and time counts by its moment: `09:00:00` and
`09:00:00.000` are the same, and so are 09:00 in Berlin and 07:00 in UTC on
a summer day. A number counts by its value: where both sides have a number
column, `10`, `10.0` and `10.00` are the same, as key and as value. Against a
text column the text has to match.

## Tolerance

Open **Tolerance** above the Ordered or Join result to count values as the
same when they are close enough, or to leave columns out of the comparison.

- **Numbers within**: two numbers count as the same when they differ by at
  most the absolute amount you type (for example 0.01), or by at most the
  percentage you type of the larger one. Either is enough. Both decimal
  marks work. Empty means exact.
- **Times within**: dates and times count as the same when they are at most
  this many seconds apart. A date counts as midnight.
- **Ignore upper/lower case** and **Ignore extra spaces**: text compares
  without regard to case, or with spaces at the ends removed and runs of
  spaces counted as one. These also apply when rows are matched on the key
  columns.
- **Leave out these columns**: ticked columns are not compared, but they
  still appear in the result.

Tolerance never pairs keys. When some cells differ only within tolerance,
the summary adds "N cells differ only within tolerance". It does not apply
to Row Hash Diff, which matches rows by fingerprint.

## Editing in Text Diff

The left pane is the file you have open, so it is a real editor: type in it
and the tab changes exactly as if you had edited it in Raw text. **Ctrl+S**
saves, the tab shows the usual unsaved marker, and the diff re-computes as
you type. Read what changed against the committed version and fix it without
leaving the comparison.

The right pane is a committed revision or a second file, with nothing to
write back to, so it stays read-only: selectable and copyable, and
keystrokes do nothing.

It is the same editor as Raw text: **Tab** indents in place by the **Tab
size** setting instead of jumping to the next control, and dragging a
selection past the edge of the pane scrolls it. Only the tab you type
becomes spaces; tabs the file already contained are left alone.

The left pane carries blank filler rows wherever the right side has a line
of its own, so the two stay aligned while you read. They are not part of
your file: type on one and it becomes a real line, leave it alone and it
never reaches the file. The pane is read-only whenever the tab is, which
covers read-only mode (**F8**), a large-file tab and a database tab without
write access; hovering **Left:** in the toolbar says which applies.

## Copying

In **Text Diff** the text is selectable: drag to mark, double-click a word,
or triple-click a line, then copy with **Ctrl+C** or right-click **Copy
selection**. The right-click menu also offers **Copy left side**, **Copy
right side**, and **Copy as unified diff** for the whole comparison. Long
lines scroll sideways within each pane rather than wrapping, so the line
numbers stay aligned.

Ordered and Join also offer **Open as table...** (beside the summary, and in
the result's right-click menu): the whole result, every row, opens in a tab
of its own, where it sorts, filters and saves like any table.

Row Hash Diff, Ordered, and Join offer **Copy table** (Ctrl+C or right-click)
for the visible result.
"#;

pub const EPUB_VIEW: &str = r#"# EPUB reader

When you open a `.epub` file, the EPUB reader is the default view. The
top toolbar shows:

- The **book title** (from `<dc:title>`).
- **Previous** / **Next** buttons to step through chapters.
- A **chapter combo** showing the full chapter list; pick any chapter
  to jump straight to it.

The chapter body renders through the same Markdown pipeline as the
Markdown view (the chapter's XHTML is converted to Markdown at load
time). Embedded images appear as a thumbnail strip beneath the chapter
text.

The flat **Table** view is still available (one row per paragraph with
`chapter`, `paragraph`, and `text` columns) and can be searched / filtered
like any other tabular file.
"#;

pub const MAP_VIEW: &str = r#"# Map view

For `.geojson` and `.shp` (Shapefile) files. The Map view is the
default; the Table view is still available with one row per feature, a
`__geometry` column holding the WKT representation, and one column per
property. Shapefiles read geometry from the `.shp` and attribute columns
from the sibling `.dbf`.

`.kml` and `.kmz` files (Google Earth, Google My Maps) open in the Map view
too: one row per placemark (`name`, `description`, `folder`, `kind`, and the
first point's `lat`, `lon`, `altitude`), with lines and polygons drawn whole.
A `.gpx` file (GPS tracks) opens in the Table view with one row per waypoint,
track point or route point (`kind`, `track`, `segment`, `name`, `lat`, `lon`,
`elevation`, `time` in UTC), and **View -> Map view** plots those points. Both are
read-only. GPX extensions such as heart rate, and KML styles, are not read.

You can also plot **any** table that has latitude/longitude columns:
open a CSV/Parquet/Excel file with columns named `lat`/`latitude` and
`lon`/`lng`/`long`/`longitude` (numeric, in range) and **View -> Map view**
becomes available, drawing one point per row. The Map toolbar shows
**Lat** / **Lon** dropdowns to correct the column choice; the points
update live.

Countries mode: a table with a column of countries and no lat/lon pair
lights up **View > Map view** too and opens in **Countries** mode, painting every
country by the rows that
name it. With both kinds of column, the **Points** / **Countries**
radios switch between them. Three dropdowns steer it:

- **Country**: the column naming the country (the first text column
  whose values mostly name one is picked).
- **Value**: the number that colours the country, or **(count rows)**
  to colour by how many rows name it.
- **Combine**: **Sum**, **Avg** or **Count** for several rows of one
  country. Greyed while **Value** is **(count rows)**.

A country is recognised from an ISO code (`DE`, `DEU`), the English
name, its name in 24 other languages (Arabic, Bengali, German, Greek,
Spanish, Persian, French, Hebrew, Hindi, Hungarian, Indonesian,
Italian, Japanese, Korean, Dutch, Polish, Portuguese, Russian,
Swedish, Turkish, Ukrainian, Urdu, Vietnamese, Chinese simplified and
traditional) or a common alias (`USA`, `UK`, `Holland`). Case and
accents are ignored and punctuation reads as a space, but word order
counts, so `Korea, Republic of` does not match.

Colours are the Chart heatmap scale: light to dark blue, or blue
through white to red when values cross zero. A legend under the map
shows the smallest and largest value; hover a country for its name,
value and row count. Countries no row names stay faint outlines.
Values that name no country are listed under **Not matched to a
country:** with their row counts (the first 20, then "and N more").
The view starts zoomed out on the world.

The outlines are bundled, so this works offline. They are countries
only, at a coarse scale: no states or provinces. Made with Natural
Earth (public domain).

Top toolbar:

- Feature count.
- **Tiles** / **Geometry only** radio. Tiles fetches a slippy map from
  the configured tile URL (default OSM). Geometry-only paints the
  shapes on a blank canvas; useful offline or to focus on the data.
- **Reset view**: re-centres on the feature centroid and resets zoom.

Interaction:

- **Scroll wheel** zooms in / out.
- **Double-click** zooms in.
- **Click-drag** pans.

The tile URL template, default mode, and "fall back to geometry on tile
fetch failure" toggle live under **Settings -> Map**. With the fallback on
(the default), Octa fetches one tile itself when a tab first shows tiles.
If that fails, the tab switches to **Geometry only** and the status bar
says why. For production
deployments please honour the
[OSM tile-usage policy](https://operations.osmfoundation.org/policies/tiles/)
or point at a self-hosted or commercial tile provider.
"#;

pub const RECORD_VIEW: &str = r#"# Record view

One row at a time, shown vertically as a list of field name / value
pairs. For tables too wide to read in the grid, where reading a single
row means scrolling sideways past forty columns.

Reach it via **View -> Record view**, or cycle to it with **F4**. It is
offered for any tab that has columns.

- The `<` and `>` buttons step to the previous / next row, and grey out
  at the ends. The **Up** and **Down** arrow keys do the same.
- Navigation walks the **visible** rows, so an active search or column
  filter narrows what you step through. The counter reads
  "Row 3 of 128" against the filtered set, not the whole file.
- Filtering away the row you were on lands you on the first row still
  visible rather than an empty pane.
- Search matches are highlighted in the values, same as everywhere else.
- **Click a value to edit it**, then press Enter or click away to
  commit. Edits go into the real row through the same overlay the grid
  uses, so undo/redo, the modified marker and Save all behave normally.
  In read-only mode (**F8**) values are not clickable.

The record view and the table view share one selection, so switching
between them keeps your place in both directions.
"#;

pub const TIMELINE_VIEW: &str = r#"# Timeline

Room bookings, shifts, holidays, projects: any table where a row has a start
and an end. **View -> Timeline** draws each row as a bar on a time axis and
outlines the bars that overlap. Offered for any table with a date or date and
time column; **F4** cycles to it.

**Columns.** **Start** and **End** pick the first two date columns by
themselves; End **(none)** turns every row into a point. **Label** is the text
written on each bar where it fits and shown when you hover one. **Lane** groups the bars into bands, one per value
(a room, a person); overlaps are only looked for inside a lane.

**Overlaps.** Bars in the same lane that share time are outlined in the
warning colour and stacked on their own track so neither hides the other. Bars
that only touch (one ends at 11:00, the next starts at 11:00) do not overlap. A
point overlaps a bar it falls strictly inside. **Open overlaps...** opens a new
tab with one row per pair: the lane, and the row, label, start and end of both,
named after your columns. `_a` is the row that starts first, `_b` the one that
starts while `_a` is still running; hover a header for what it holds.

**Rows not drawn.** A row that ends before it starts is counted in the line
above the timeline (hover it for the row numbers), and so is one whose start or
end holds something that is not a date, such as `tbd`. A row without a start is
left out and counted.

**Moving around.** Drag or scroll to move (Shift scrolls sideways), Ctrl and
scroll to zoom, double-click or **Fit** to see everything. **Time + / -**
zooms only the time axis, **Lanes + / -** only the lanes, so a year of data
fits on one screen with every lane still readable. The view stops at the
first and last bar instead of scrolling on into empty years, and the time
axis labels follow the zoom: years, months, days, then hours. Click a bar to select its row, then switch to Table or Record view
to land on it. The timeline follows the search and column filters.

**Elsewhere.** `octa --overlaps FILE --overlaps-lane room` prints the same
pairs and exits 1 when there are any, or when a start or end cannot be read; the `find_overlaps` MCP tool does the
same for the Assistant.
"#;

pub const FORECAST: &str = r#"# Trend, Forecast and Seasonality

On a **Line** chart over dates or numbers, the row above the plot adds:

- **Trend**: a straight line through the points, or a moving average (one
  season when the dates show one, else 5 points).
- **Forecast**: how many periods to forecast ahead; 0 is off. Each line gets
  a continuation with an 80% range (darker) and a 95% range (lighter), both
  widening further out.

The model is Holt-Winters: level, trend and a season read from the spacing
(24 hourly, 7 daily, 52 weekly, 12 monthly, 4 quarterly), used once there are
two full cycles of history. **Advanced** lets you set the season length
yourself.

The points must be evenly spaced and at least 4. Bucket uneven data first
with **Analyse > Time series**. Monthly, quarterly and yearly forecasts land on
the same day of the month as the data, and month ends stay month ends.

**Forecast to table** opens the forecast values and ranges in a new tab.
Exports include the lines; the bands are drawn there as two 95% lines.

## Seasonality to table

Tells a spike that is unusual from one that comes every season. Each line
is split into `trend` (the average over one whole season around each
point), `seasonal` (the repeating pattern, how far each month or weekday
usually sits above or below the trend) and `rest` (what neither explains).
A large rest is the unusual part. The split opens as a table in a new tab,
with a line chart of it in a second tab beside, and their hint says how
much of the movement around the trend the pattern explains.

The season length comes from the spacing, as for the forecast, or from
**Advanced**. Yearly data and plain numbers need it set there. Two full
seasons of history are needed; when the split cannot run, the reason is
shown under the row. How much the pattern explains is only said from three full
seasons on: two always match their own average well, whether there is a pattern
or not. A missing month or day is fine, the other points keep their place in
the season.

An example, from `samples/features/monthly_sales.csv` (four years of monthly
sales with a summer peak), `month` as X and `sales` as Y:

| x          | value | trend  | seasonal | rest  |
|------------|-------|--------|----------|-------|
| 2022-01-01 | 98.4  |        | -16.472  |       |
| 2022-06-01 | 145.4 |        | 25.528   |       |
| 2022-07-01 | 142   | 123.25 | 17.972   | 0.778 |
| 2022-08-01 | 135.6 | 124.35 | 10.528   | 0.722 |

A January usually sits about 16 below the trend and a June about 26 above it,
so a high June is the season, not news. July 2022 is 142, of which the trend
explains 123.25 and the season 17.972, leaving a rest of 0.778: nothing
unusual. The first six months have no trend yet, since half a season of
history is missing before them.

Also on the command line as `--seasonality` and through MCP as
`seasonality`.
"#;

pub const CHART_VIEW: &str = r#"# Chart

Plot the active table as a histogram, bar, line, scatter, box, heatmap, Pareto or
calendar chart.
The chart opens as its own **tab** -- not a mode of the source tab --
so you can have several charts of the same data running at once.

Trigger via **Analyse > Chart...** or **F5** (remappable). The entry is
hidden on string-only tables since there's nothing to plot. The chart
view only opens for a table with at least one numeric column.

## Chart kinds

The leftmost combo in the control bar picks the chart kind:

- **Histogram**: numeric / Date / DateTime X, no Y. Frequency count,
  binned via Sturges' rule by default (untick **Auto (Sturges)** to
  set the bin count by hand).
- **Bar**: categorical or numeric X, one or more numeric Y. Groups
  rows by X and aggregates Y(s) via the **Agg:** picker
  (Sum / Avg / Count / Min / Max). Caps at `chart_max_categories`
  (default 200) distinct categories. The Heatmap shares this cap,
  applied to X and Rows each.
- **Line**: numeric / Date / DateTime X, one or more numeric Y. One
  polyline per Y column. Points are auto-sorted by X.
- **Scatter**: numeric / Date / DateTime X, one or more numeric Y.
  Disconnected points.
- **Box**: one or more numeric Y, no X. Tukey 5-number summary per
  Y column (whiskers extend to the actual values within 1.5 * IQR).
- **Heatmap**: **X:** columns, **Rows:** rows, one cell per pair.
  Each cell is the **Agg:** aggregate of the value column (the first
  ticked **Y:**; Count needs none). See Heatmap below.
- **Calendar**: a date or date-time **X:**, a value in **Y:** and an
  **Agg:**; one square per day. See Calendar below.
- **Pareto**: the columns of Bar, drawn sorted largest first with the
  running share of the total as a line. See Pareto below.

## Heatmap

The **X:** column makes the columns, the **Rows:** column the rows,
and each cell is the **Agg:** aggregate (Sum / Avg / Count / Min / Max)
of the value column for that pair. Pairs that never occur stay empty.

- **Colour scale**: one blue ramp, light for the smallest value and
  dark for the largest. When the values cross zero it turns blue
  (negative), white (zero), red (positive). The colours are fixed, not
  taken from the theme, so the window and the export agree.
- **Labels**: a cell shows its value once it is big enough to hold it.
  Enlarge the window or chart fewer categories to see them. Row and
  column names thin out when they would overlap.
- **Hover**: a cell shows its X value, its Rows value, its value (a
  bare number, without the aggregation name) and the number of rows
  behind it.
- **Category cap**: X and Rows are each limited by **Settings >
  Performance > Chart max categories**, which you can change. Above it
  the chart shows the exact number instead of drawing; filter the table
  first. A missing value is its own category, listed last.

## Calendar

One square per day, laid out like a wall calendar: a column per week, a
row per weekday, weeks starting on Monday, and one band per year with
the newest on top. Rows from the same day are combined with the
aggregate; days with no rows stay empty, as does a day whose value is empty (any
aggregation but Count), and rows without a date are
skipped. If no row holds a date the chart says so. Colours work as in
the heatmap. Hover a square for its date and value. There is no category
cap.

## Pareto

Bars sorted largest first, with a line for the running share of the
total: the picture behind "a few customers bring most of the revenue".
Pick the category as **X:**, one value column in **Y:** and an
**Agg:**, exactly as for Bar. Only the first ticked Y column is drawn.
The line ends at 100 percent, which sits level with the tallest bar,
and every point carries its percentage (up to 30 bars; beyond that the
labels would overlap, and the export's percent scale on the right edge
still reads them). The line is left out under a log scale and when a
bar is negative, since neither is a share of a total. The category cap
of Bar applies. To write the classes into the table, use the **ABC
class** kind of Calculated columns.

## Dates on the axes

Date columns chart as "days since 1970-01-01", DateTime columns as
"seconds since the Unix epoch". The parser accepts ISO, dotted
European, slashed European, and slashed US date formats; for
timestamps add the time component with optional fractional seconds
and an optional trailing `Z`.

## Bar charts: categorical X axes

Bar charts with a string X column (e.g. country codes) show each
category as its own tick with the category name as its label -- not
a numeric index. Categories appear in first-seen order so the X
axis matches the source table.

## Customise

The **Customise** collapsible exposes:

- **Title**: free text rendered above the plot.
- **X-axis label** / **Y-axis label**: override the column-derived
  defaults.
- **Legend**: Off / Top-left / Top-right / Bottom-left / Bottom-right.
- **Grid**: tick to draw the background grid lines, untick for a
  clean plot area.
- **Series**: per-Y-column **Label** override (used in the legend +
  tooltip) and a custom **Colour** picker.

### Y axis

- **Min / Max**: force fixed bounds (both must be set).
- **Step**: custom grid step in original-data units.
- **Integers only**: format Y ticks as whole numbers.
- **Log scale**: apply log10 to Y before plotting; non-positive
  values are dropped, axis label gets a `(log10)` suffix.

## Exporting

Three buttons sit on the right of the row above the plot:

- **Export PDF**: one-page vector PDF (via `svg2pdf`).
- **Export PNG**: 2x retina-resolution raster PNG (1600 x 1000 px).
- **Export SVG**: the hand-emitted SVG itself.

Heatmap and Calendar export too. The exported calendar is simpler than
the window: no month or weekday labels, and the years run oldest first.

All three formats are derived from the same SVG and look identical
regardless of window size or DPI.

## Sampling

Above **Settings > Performance > Chart max points** (default 25,000),
Histogram / Line / Scatter evenly-spaced downsample. Bar, Box,
Heatmap and Calendar always work off the full input.

## Values without a place

Empty cells, text, NaN and infinity have no place on an axis and are left
out, in every kind of chart. So are values beyond 1e300 in either direction.

## Interacting

- **Drag** pans.
- **Mouse wheel** zooms.
- **Right-drag a box** zooms into that region.
- **Double-click** resets to auto-bounds.
- **Hover** a point or bar to see its coordinates in a tooltip.

## On a live database

A chart opened from a database tab that holds only part of its table draws
over the whole table, asking the database, heatmaps and calendars included:
the grouping runs on the server and only the cells come back; see Analyses
on Live Databases.
"#;

pub const SQL_VIEW: &str = r#"# SQL View

The **SQL Query** view exposes the active table to an in-memory DuckDB
connection as a table named `data`. Press **Ctrl+Enter** to run the
query under the cursor. On a large-file tab, `data` is the whole file instead,
scanned where it lies, not the page on screen (see **Large Files**).

**Not only SQL.** The panel is called SQL, but it also queries databases
that have no SQL. Set **Run on** to a saved connection and the editor takes
that database's own language:

- **MongoDB**: queries written as in mongosh, such as
  `db.orders.find({ status: "A" })`.
- **Elasticsearch and OpenSearch**: requests as Kibana's Dev Tools writes
  them (`GET orders/_search` and a JSON body), or their SQL.
- **Cassandra** CQL, **DynamoDB** PartiQL and **Cosmos DB** its own
  SQL-like language.
- **Firestore** has no query language, so query a collection through a
  library.

On MongoDB every part of the editor works in its language: Run, Format,
Ask, Explain, problem marks, autocomplete, Toggle comment (`//`), History,
Snippets, editor files (`.js`), Export, Write result to DB and Open as tab.
The others speak a form of SQL, so the editor treats them as SQL. Hovering
**Analyse > SQL** or **Run on** says this too.

- **Mark part of the editor** and Ctrl+Enter (or Run) runs only the marked
  part, so one editor can hold several statements.
- **Colours**: keywords, strings, numbers and comments each get their own
  colour, as in the Raw view, light or dark with the theme. A query longer
  than **Settings > Performance > Syntax-highlight size cap** (1 MB) is
  drawn plain, with everything after `--` faded.
- **Problems are marked while you write**: once you stop typing for a
  moment, a mistake such as two commas in a row is tinted and underlined in
  red, and a line under the editor names it; hover the mark for the same
  words. With **Run on** local DuckDB, DuckDB's own parser checks the text
  (one problem at a time, nothing runs). On a server connection a few checks
  that hold in every SQL dialect run instead (two commas in a row, a bracket
  or quote or `/* */` comment never closed), so valid Databricks SQL or T-SQL
  is never flagged. Switch it off in **Settings > SQL > Editor > Mark
  problems** (on by default).
- **F12** comments or uncomments the marked lines (or the caret's line):
  `--` goes in front of each line's first character, or, when every
  marked line already starts with `--`, that first `--` is removed.
  Mixed lines all get commented. A `--` after code only goes when the
  selection lies inside that comment.
- **Format** lays the query (or the marked part) out one clause per line,
  indented. Comments are kept and the meaning does not change. Strings,
  numbers and a column called `status` or `month` stay as typed. The style is
  set under **Settings > SQL**, with a live preview: keywords upper, lower or
  as written; 2 spaces, 4 spaces or a tab; commas at the end of a line or at
  the start of the next; `JOIN` level with `FROM` or under it; how long a
  list, a clause or a bracket may be and stay on one line; blank lines
  between statements; a closing semicolon. **Whole query on one line**
  only tidies spacing and keyword case, and writes `-- note` as
  `/* note */`, which would otherwise swallow the rest of the query. **Format
  SQL** can be bound to a key under **Settings > Shortcuts**.
- The editor has line numbers, syntax-aware case conversion (UPPER / lower)
  via right-click, and a chip-style autocomplete row showing the column
  names, table, schema and catalog names and SQL keywords that contain
  what you typed, anywhere in the name (`se` finds `session`, `house` and
  `user_id`), those starting with it first. On a live
  database tab running on the server, the server's catalogs, schemas and
  tables are offered too, and on any tab whose **Run on** points at a
  connection the columns of every server table the query names are
  fetched in the background. The list shows only while you type a word:
  a click, an arrow key or marking text closes it, so a marked name never
  opens it. **Up / Down** move through the suggestions,
  **Enter** or **Tab** takes one, and **Esc** closes the list but keeps you
  in the editor, so the next **Enter** is a line break. Disable
  autocomplete in **Settings > SQL > Autocomplete** (on by default).
- The faded template in an empty editor becomes real text on **Tab**,
  ready for Ctrl+Enter.
- **Find and replace**: with the keyboard in the editor, **Ctrl+F** opens
  the find box over the editor's top right and **Ctrl+H** the same box with
  its replace row under the find field, as in VS Code. Text marked on one
  line becomes the search. Matches are found in any case and highlighted, the
  box counts them, **Enter** goes to the next one and **Shift+Enter** to the
  previous one. **Aa**, **W** and **.\*** switch to matching capitalisation,
  whole words and regular expressions. **Replace**, or Enter in the replace
  field, swaps the current match, **All** every match; Ctrl+Z in the editor
  takes it back. **Escape** closes the box and returns to the editor.
- **Several carets**: Alt+click or Shift+Alt+Down adds one (by default,
  both can be changed), and typing then happens on every line at once (see
  **View Modes**, Raw text). Autocomplete waits while there is more than one
  caret.
- **Run on** picks where the query runs: **local DuckDB**, or any saved
  database connection. A connection runs the query straight on that
  server, where every table is queryable by its real name without a
  library. A database tab starts on its own connection.
- **Queries run in the background**, local ones included: the result area
  shows a spinner and the time so far, Run turns into **Cancel**, and the
  window keeps responding. `data` (the active table, edits included) is
  copied into DuckDB in the background when the panel opens and again at
  the first Run after the table changed; the status bar says when a copy
  is running. While a copy runs, or a statement that changes `data`
  (UPDATE, DELETE, INSERT), the tab is read-only; a plain SELECT leaves
  it alone.
- **Copying results**: click a cell, **Ctrl+click** more cells,
  **Shift+click** a rectangle, click a **row number** for the whole row.
  Click a **column header** to mark just its name, which **Ctrl+C** then
  copies (Ctrl+click marks several names, copied as one tab-separated
  line). **Double-click a column header** for the whole column
  (Ctrl+double-click adds or removes one of several). **Double-click any
  cell** to mark its whole row, and again to take the mark off
  (Ctrl+double-click for several rows). **Ctrl+C** copies the selection
  as tab-separated text; right-click offers Copy cell, row, column,
  selection and all. Right-click a column header for **Copy column
  name(s)**: its name, or every marked or selected column's, one per line.
- **Fit columns** makes every result column as wide as its name and its
  longest loaded value need, however far down that value is. Drag a column
  edge to change one by hand. The **Auto-fit SQL result columns** shortcut
  does the same; it is unbound, give it a key under **Settings >
  Shortcuts**.
- **Open result as tab...** opens the whole result as a new tab of its
  own, to edit, filter or save like any other table.
- Results render under the editor with a **row counter** above the grid,
  followed by how long the query took in brackets (`1234 result rows
  (84 ms)`, seconds past one second; a failed query is timed too)
  (display-only; it is never part of the data or an export); errors render
  in red. Numbers show with thousand separators and the number style of
  **Settings > Table View**, display only like in a table: Copy and Export
  carry the plain values.
- Results arrive **one page at a time**. A SELECT is computed once inside
  DuckDB and the first **Settings > SQL > Result rows per page** rows
  (1,000 by default) go to the grid; scrolling near the end fetches the
  next page. The counter shows `1,000 / 8,432,109 result rows`, and the
  total is an exact count over the whole result. Set the page size to 0
  to load everything at once. Export and Write result to DB read past the
  page on screen. A DuckDB file takes every row. A SQLite file stops at the
  Initial-load row cap (Settings > Performance): the rows up to it are written,
  and a banner on the tab says so until you dismiss it. A result from a query run
  on a connection goes into a DuckDB or SQLite file as the rows the server
  returned: its tables exist only there, so the query is not run again.
- Queries run **on a live database connection** are not paged: they
  honour the initial-load row cap (**Settings > Performance**, default
  2,000,000) and the counter notes "row cap reached" when a result stops
  there.
- **Your other open tabs are queryable** under a SQL-safe version of
  their own tab names, so joining two open files needs no attach step.
  The panel names them once; switch it off under **Settings > SQL >
  Query other open tabs**. The copy runs in the background and the
  status bar says so. Tabs above **Max rows to register** are left out,
  because registering copies their rows.
  A tab from a live database connection is never copied: on the server
  its sibling tables already join by their real names.
- **Ctrl+Shift+E** (default) exports the current SQL result.
- The panel can be docked Bottom (default), Top, Left, or Right via
  **Settings > SQL > Panel position**.
- **Maximise** in the panel header lets the panel fill the window,
  **Restore** docks it again. Opened on an empty tab the panel starts
  maximised; opening a file into that tab docks it.
- **Several editors**: **+** in the toolbar (or **Ctrl+T**) opens another editor beside
  the others, each with its own query and result. Click into one (or its
  result) to make it the one Run, Format, History and Export act on; it
  gets an outline. The small x above an editor closes it.
- **While a query runs** the result area shows a spinner and the time so
  far instead of the previous result, with **Cancel** to stop it. Local
  queries run in the background too, so the rest of the window stays
  usable; a query that changes `data` keeps the tab read-only until it
  is done.
- **An editor stays until you close it.** Closing its tab, opening a file
  into it or refreshing it leaves the editor as it was, with its text, file,
  result, connection and workspace, and a query still running lands its result
  there. When you close the tab on screen, the next tab takes your editors over
  if it shows a table and its own editors are empty. Otherwise they get a tab of
  their own at the end of the tab bar, as they do when you close a tab in the
  background. Three things do close an editor: its own **x**, closing the tab
  after closing the panel, and closing a tab that holds nothing but editors
  while no other tab can take them. Switch it off under **Settings > SQL > Keep
  the SQL editor open**.

## Ask

Type what you want in plain words ("revenue per country, biggest first")
and Octa writes the SQL into the editor at your cursor. It is never run
for you: read it, change it if you like, then press Run. Only one
statement that reads is ever produced (a SELECT, WITH, VALUES or
DuckDB's FROM, with as many UNION ALL parts as it takes), so Ask cannot
hand you a statement that changes data.

**Your question stays in the box** after the answer, after an error and
when you pick another assistant. Change it and ask again: the next answer
takes the place of the query Ask wrote before, as long as you have not
changed that query, and otherwise goes in at the cursor. **Undo** in the
line under the box puts the editor back. Ask sees what the editor holds
and the question before, so "now only 2024" works.

- The **x** button clears the question and the message under it. The
  editor stays as it is.
- **Questions** lists what you asked here before. Picking one puts it back
  into the box and sends nothing. **Clear questions** forgets them. How
  many are kept is **Questions Ask remembers** under **Settings > Chat /
  Assistant > Global options** (50, and 0 keeps none).
- **The line under the box** shows who is asked and for how long, with
  **Cancel**, and afterwards what came of it. An error stays there, to
  read and copy, until the next question.

**Checked before you see it.** For a query on your local tables, DuckDB
checks it against empty copies of them, without running it. A query it
would refuse goes back to the assistant once. If it still fails, it is
inserted all the same, with DuckDB's reason under the box. A query for a
database server is not checked, and neither is one while a library's
`name.table` tables are part of the workspace.

A dropdown beside the box picks which assistant answers, the same
control the search bar's Ask has. It is per tab and starts on whatever
the chat panel is set to, so one question can go to a bigger model
without changing the panel; with only one profile configured there is
no choice to make and the dropdown stays away.

**Ask never picks a table for you.** The table of the tab counts as chosen,
and so does any table you name in your question. With neither, it writes a
standalone query from your words, with placeholder names to replace, or
builds the data you ask for with VALUES or generate_series.

With a table in the tab, Ask sends its column names, their types and the row
count to the chat profile you have configured, with the text in the
editor, the question before and today's date. It does not send the data
itself, unless **Ask sends example values** is on under **Settings > Chat /
Assistant > Global options** (off by default): then up to five different
values of each column go along. Hover the box to see which applies. When
the panel is set to run on a server, the query is written
in that database's dialect against the real table name.

On a database tab set to run on the server, Ask also looks up the
foreign keys the database declares for that table and sends the tables
one hop away, with their column names and the key each join uses. It
looks in the table's own schema, so a related table parked in a
different schema is named without its columns. That
is what lets it answer "who spent the most" with a join instead of
guessing. It reads the catalogue only, never any rows, and only joins
the pairs the server declared. Databases that accept foreign keys
without enforcing them (Redshift, Snowflake, Databricks, BigQuery) often
declare none, and a catalogue you may not read is skipped in silence: in
either case Ask asks about the one table, as before. When the connection
is busy or slow, Ask waits five seconds for the keys and then goes on
without them. A local (DuckDB)
query never gets this, because the neighbouring tables are not there to
join.

A local query gets the **workspace** instead: every table registered
from another tab and every table of a library a query in this editor
already used, with their columns, so Ask can write a join across them
and call each one by its real name. The list is capped at 12 tables and
40 columns apiece to keep the request small. A library no query used yet
is not reached for this. On a server tab the row count sent
is the table's own, not the size of the page currently on screen.

On a tab with no table of its own, or one set to run on a connection it has
no table on, Ask describes only the tables your question names: the whole
name in any case, so "orders" finds `orders` but "order" does not. It looks
in the workspace or, set to run on a connection, in that connection's
schemas. On engines with catalogs (Snowflake, Databricks, BigQuery) those are
the schemas you have opened in the Databases sidebar. Nothing else about the
connection is sent to the assistant.

Ask is greyed out only when no chat profile is set up. Hover it to see
whether a table is chosen.

The search bar has a sibling Ask toggle that produces filters rather than
a query, under the same one-request rule.

## Workspace

The workspace tree, the Inspector, the editor and the results are
stacked panes sharing the panel's height. Drag the line between two of
them to move that boundary: the space comes from the pane beside it, the
others keep theirs, and no pane is ever drawn over another. The panel's
own outer edge gives all of them more room at once.

Each tab owns a persistent SQL **workspace** that outlives individual
runs. The collapsible Workspace section above the editor lists what is
queryable:

- `data` - the active table, unsaved edits included. It is copied in
  again at the first Run after the table changes, so querying an
  unchanged table again costs no copy; **refresh** next to `data` copies
  it at once.
- **Your libraries**: every database, schema, table, folder, file or
  cloud folder named under Settings > Libraries, used by that name
  (`FROM sales.orders`) while the **Libraries** button beside **Run on**
  is on; off, they are greyed and a query naming one is not run.
  Opening a library lists its schemas and tables, as the Databases
  sidebar does, and is the only thing in the list that connects. Each
  library's row says whether a query used it yet; **+ New library...**
  opens the form. See **Libraries**.

Clicking any table shows it in the **Inspector** (columns, sample rows,
Copy / Insert / Run buttons). The SQL panel also opens on an **empty
tab** (Analyse > SQL): query your libraries without opening a file -
there is just no `data` table then.

## History and snippets

The SQL toolbar offers two ways to reuse queries:

- **History** lists the queries you have actually run, newest first, each
  with when it ran (date and time), where it ran (connection, cloud object
  or file), how long it took and how many rows came back. Hover one to see the whole query. Pick
  one to add it below what the editor already holds; it comes in marked,
  so **Run** runs just that query. **Clear history** forgets the lot. It
  is one list for every SQL editor, kept between sessions.
  **Settings > SQL > Query history** switches it off or changes how
  many are kept (20 in total by default, 0 keeps all). Turning it off also deletes what was kept, since
  a query can carry values out of your data. **A picked query replaces
  the editor text** (off by default) makes a query picked here or inserted
  from Snippets replace the editor text instead.
- **Snippets** opens a manager window for a saved library of named queries
  that persists across sessions. Use **Save current query as snippet...**
  to store the editor content under a **name** and an optional
  **description**; each snippet has **Insert** (add it below the editor
  text, marked so **Run** runs just that query, the same as History) and
  **x** (delete, after a question you can switch off with **Don't ask
  again** or in Settings > SQL). The window has minimise / maximise / close controls
  and is resizable. Snippets live in `sql/sql_snippets.json` in Octa's config
  directory.

## Saving and opening SQL files

The **File** button in the SQL toolbar reads and writes `.sql` files.
**Open...** puts a file in an empty editor, or in a new editor after the
others (appended at the right) when the active one holds text. A file
bigger than **Settings > Performance > Raw view size cap** is refused, and so is
a file that is not UTF-8 (a UTF-16 script from SQL Server Management Studio,
say): save it as UTF-8 first. **Save** writes the editor back to its file (an editor
without one asks where, like **Save as...**); **Ctrl+S** does the same
while you type in the editor and saves the table everywhere else. The
editor shows the file name above the text, with `*` while there are
unsaved changes. Octa does not ask about unsaved changes on close, so save
first. With Reopen last session on, the editor comes back with your text and
its file, showing `*` if the two differ. With Keep earlier versions on, Save keeps the replaced file like any
other save. Files keep their line endings (CRLF stays CRLF). **Open SQL file...**
and **Save SQL file as...** can get a key under **Settings > Shortcuts**.

## Two columns with one name

SQL does not tell capitals A to Z apart in a column name, so a table holding
`Name` and `name`, or `v` twice, cannot keep both names. The later column gets
the next free number: `name_2`, then `name_3`, skipping any name the table
already has. The status line says so when the table is copied into SQL,
`octa --sql` prints a `note:` line, and the MCP tool `run_sql` lists them as
`renamed_columns`. After an `INSERT`, `UPDATE` or `DELETE` the tab keeps its
own names. A tab in large-file mode and `--stream` are read by DuckDB itself,
which numbers from `_1` (`name_1`) and does not say so.

## Dates with an offset

A CSV keeps a value such as `2020-07-01T09:35:48+02:00` as the file wrote it.
In SQL such a value is its moment, on the UTC clock (on the column's own clock
when the column names a time zone): `09:35+02:00` is `07:35` and `09:35-05:00`
is `14:35`, so the two sort and compare seven hours apart. A value without an
offset stays the clock it shows.

## Two time zones in one query

SQL reads a column with a time zone as the clock you see in the table, so it
compares clocks, not moments. On a summer day `07:00` in a UTC column and
`09:00` in a Berlin column are the same moment, but in SQL they are different,
and two rows that both say `09:00` are equal.

To compare by the moment instead, switch on **Settings > SQL > Time zones >
SQL compares dates by the moment**. Then those two rows are equal in every
comparison, sort and SQL `JOIN`, every column with a time zone reads in UTC in
the query and in the result, and a column without one counts as UTC beside a
column that has one. After an `INSERT`, `UPDATE` or `DELETE` the table shows
its own time zone again, with the same moments. The setting also holds for
`octa --sql` and the MCP tool `run_sql`. While it is off, the two times of the
hour that happens twice in autumn are one clock in SQL, and an `INSERT`,
`UPDATE` or `DELETE` brings both back as the first of them, so switch it on
before changing a table that holds that hour.

Files that DuckDB reads by itself always compare by the moment: a tab in
large-file mode, `--stream`, an attached DuckDB file, a library of Parquet
files. While the setting is off, such a column reads on the clock of this
computer, so switch the setting on for a query that puts it beside a loaded
table.

**Data > Join tables...** has a setting of its own in the same place, and it
compares by the moment unless you switch it off.

## Queries from DuckDB 1.x

Octa's SQL engine is DuckDB 2.0. A query written for an older version runs the
same, apart from these:

- `list_transform(l, x -> x + 1)` is an error now. Write `lambda x: x + 1`.
- `a // b` and `a % b` are an error where `b` is 0, instead of NULL. `TRY(a // b)`
  gives NULL again. `a / b` still gives infinity there.
- `text ~ 'pattern'` finds a match anywhere in the text.
  `regexp_full_match(text, 'pattern')` asks for the whole text, as `~` did before.
- `X'41'` is bytes instead of text.

A `.duckdb` file Octa makes opens in DuckDB 1.0 and later (1.5 and later when it
holds a `VARIANT` column), and a file that was there before keeps the format it
has.

## CREATE TABLE opens a new tab

A `CREATE TABLE` or `CREATE VIEW` statement turns into a new tab named after
the table, with the declared columns and types (`CREATE TABLE people (id
INTEGER, name VARCHAR)` gives an empty grid to type into; `CREATE TABLE top
AS SELECT * FROM data ORDER BY score DESC LIMIT 10` gives a tab with those
rows). The tab you ran it from is untouched, so this works from an empty tab
with nothing open, and it is not blocked by read-only mode: a new tab is not
an edit. The table is handed over rather than kept, so `x` is not queryable
from the original panel afterwards; switch to the new tab and it is `data`
there. A table created inside a library is left to its source (libraries
are read-only, so DuckDB refuses it anyway).

## Mutation highlight

After a mutation query (`INSERT` / `UPDATE` / `DELETE`) that changes the
table, Octa briefly marks the changed cells and any new rows in green so
you can see what the query did. Turn this off, or change how long it stays
(in seconds), under **Settings -> SQL** (**Highlight SQL changes** /
**Highlight duration**). The marks clear themselves automatically.

The workspace's DuckDB connection is per tab and persistent: what a
query set up there stays across runs and is dropped when the tab
closes. Mutations change the in-memory table only; save the file to
persist them.

## Explain a query

**Explain** sits beside Run. It shows how the database would carry out a
query, without running it. It takes the marked text, or the whole editor
when nothing is marked, and explains one statement at a time. Nothing is
executed (Octa never uses EXPLAIN ANALYZE), so it is safe on read-only
connections, and explaining a DELETE deletes nothing. A semicolon anywhere
but at the end is refused, even inside text or a comment, so nothing after
it can reach the database.

The plan comes in three views, and the choice is remembered per editor:

- **In plain words** (first): the steps numbered in the order the database
  works through them, with plain names, the table each step reads and the
  rows the database expects. Each step also says what sets it apart, in the
  query's own terms: the condition it keeps rows by, how many rows a limit
  keeps, what a group or sort goes by. A join or union says which earlier
  steps it combines. Steps that have no plain name (internal bookkeeping
  such as Spark's exchanges) are left out here; the other two views show
  every step.
- **Table**: the same steps as rows, with depth, step, table, estimated
  rows and detail.
- **Server's own**: the plan exactly as the server printed it, with every
  technical detail.

Explain works on **local DuckDB**, DuckDB file connections, PostgreSQL,
YugabyteDB, MySQL / MariaDB, Databricks, BigQuery and MongoDB (a query
in MongoDB's own language). On other engines the button is greyed out and
its hover text names the engine. On BigQuery the plan shows the bytes the query
would read, never a price. Databricks and MongoDB plans carry no row
estimates, so that column stays empty there. Databricks also filters while it reads, so the
condition shows on the table read, and it groups and sorts in two rounds
(each part of the data first, then all of it together), so those steps can
appear twice.

On the local DuckDB, Explain does not run while a query runs or the table
is still being copied into SQL; the editor says so. Press it again once
that is done. When the table changed since the last Run, Explain copies it
first, in the background, and shows the plan when the copy is done.

The shortcut **Explain query plan** ships unbound; bind it under
**Settings > Shortcuts**. On the command line use `--explain`, and in MCP
pass `explain: true`.
"#;

pub const LIBRARIES: &str = r#"# Libraries

A library gives a name to something you query often: a whole database, a
catalog, a schema, a single table, a folder or a file on this computer, or a
folder or object in a cloud connection. With the SQL panel's **Libraries**
button on, every editor knows your libraries by that name, so a query uses them
together with `data` and your other tabs, in joins, UNIONs, subqueries and CTEs:

```sql
SELECT o.id, c.region FROM sales.orders o JOIN raw.customers c USING (customer_id)
```

## Making one

The SQL workspace's **+ New library...** opens **Settings > Libraries**,
where you can also go yourself. **Name** is what a query writes (letters,
digits and underscores, not a word SQL already uses; Save is greyed with the
reason).
**Source** is a database connection and, with **Pick...**, the part of it; a
folder or file on this computer (**Table in the file** picks one table of a
workbook or database file); or a cloud connection and a folder or object.
**Subfolders** says how a folder library reads the folders below it (greyed
for a database, a file or one cloud object). **Write it as** shows how a
query names the tables. **Test connection**
reaches the source and fetches no row, and stays quick however big the source
is. A database is only logged in to. A cloud folder is asked for its first
object and a cloud file whether it is there, one request each, so it says
**Connection OK** without counting tables. A folder or file on this computer
also says how many tables it maps.

Quicker: **Add as library...** on a connection, catalog, schema or table in
the Databases sidebar, a folder or object in the Cloud sidebar, or a folder or
file in the file tree. A Delta, Iceberg or Lance folder starts at **The
folder is one table**. The same entry is on a tab's right-click menu, for
the file, sheet, database table or cloud object the tab came from; it is
greyed out, with the reason, on a result tab, a temporary copy and a file
out of a password protected zip.

**Hide a library** you rarely use: right-click its name in the SQL panel's
workspace list and choose **Hide**. It leaves the list, and a greyed **Hidden
(n)** line under the libraries counts what is hidden. Click that line to see
them, then **Show** beside one (or **Show** on its right-click menu) puts it
back. A hidden library still works in every query and its name still
completes in the editor; it also stays in Settings > Libraries.

**Change the order** of libraries with the `::` handle in front of each one:
drag it up or down, or click the arrows to move it one place. The SQL
panel's workspace list shows them in this order once you press **Apply** or
**Save**.

| The library maps                                   | A query writes      |
|----------------------------------------------------|---------------------|
| One table, file or cloud object                    | `orders`            |
| A schema, folder, cloud folder, SQLite file, MySQL database | `sales.orders` |
| A database with schemas, a DuckDB file, a catalog  | `shop.sales.orders` |

## Subfolders

A folder library, on this computer or in the cloud, reads the folders below it
the way **Subfolders** says:

- **Left out** (the default): the files directly in the folder, `raw.customers`.
- **Each file is a table**: every file at any depth, its folder the middle
  part of the name, deeper folders joined with `_`: `raw.crm.contacts`,
  `raw.finance_2026.invoices`. Files at the top keep the short form.
- **Each folder is a table**: each folder directly below is one table of all
  the files under it, `lake.orders`. Folder names such as `year=2026` become
  columns. Files at the top stay tables of their own.
- **Files of one name are a table**: files with the same name at any depth
  are one table, `exports.orders`, with a `folder` column saying where each
  row came from (`folder_2` when the data has a `folder`).
- **The folder is one table**: the whole folder under the library's name, a
  Delta, Iceberg or Lance table or all the part files below it.

Columns are matched by name. A file packed with gzip or zstd
(`orders.csv.gz`) is read like its unpacked twin and named `orders`, here and
in the cloud. **Each folder is a table** and **The folder is
one table** read Parquet, CSV and JSON Lines files and leave out the rest
(the status line counts them). A folder and a file of one name become
`orders` and `orders_2`. In the cloud, every file of a table is downloaded the
first time a query names it and kept while the object is unchanged (large
Parquet files are the exception, see below); each query lists the folder again.

A cloud folder read with any choice but **Left out** is listed object by
object, at any depth, and a public bucket can hold millions of objects. The
listing stops at **Objects listed in a cloud folder at most** (Settings > SQL >
Libraries, 100,000 by default, or **Unlimited**), and the query and the
workspace list say the folder holds more. Point the library at
a folder further down (`csv/by_year/` rather than the whole bucket), or raise
the limit.

## Large Parquet files in the cloud

A Parquet table of 64 MB or more, all its files together, is not downloaded
when a query needs only a part of it. DuckDB reads that part in the bucket: the
columns the query mentions, the rows its conditions leave, or the first rows of
a LIMIT. Change the size with **Read Parquet in the bucket from (MB)** under
Settings > SQL > Libraries: 0 reads every size this way, a very large number
none.

The files are still downloaded whole when the query needs all of them (SELECT *
without a condition or a LIMIT), when an up-to-date download is already there,
when the table holds CSV, JSON or anything else that is not Parquet, over SFTP,
WebDAV and Hugging Face, on Google Cloud without an HMAC key pair, when a file
name holds one of `* ? [ ] { } # %`, and when reading in the bucket fails.

What was read is kept and reused while the files are unchanged, by every query
that needs nothing beyond it. Other columns are read from the bucket again. No
row limit applies. The first such query downloads DuckDB's `httpfs`, `azure` or
`aws` add-on.

## Delta, Iceberg and Lance tables

Such a folder holds files plus a log of which of them are the table now; the
others hold deleted or replaced rows. Octa reads the folder as the table,
never as its files: with **The folder is one table** for a library at the
folder, and as one table of **Each folder is a table** below. Any other choice
at such a folder is refused with the reason, and **Each file is a table** and
**Files of one name** leave such folders below out.

In the cloud DuckDB reads them with the connection's own credentials: Delta
and Iceberg on S3, S3-compatible storage, Azure, and Google Cloud with the
connection's **HMAC access ID** and **HMAC secret**; Lance on S3 only; nothing
over SFTP or WebDAV. The credentials stay in memory, in a DuckDB session of
Octa's own that runs only Octa's read, so a query can never write to the
bucket with them. The table is fetched like a database table, only the
columns and conditions the query needs, and reused while its log is
unchanged. The first query downloads DuckDB's add-ons for it (`delta`,
`iceberg`, `lance`, `httpfs`, `azure` or `aws`).

A name one or two letters off a library's (`titanic` typed, the library
saved as `titantic`) finds no table, and the error starts with **No library
is called titanic. Did you mean titantic?** The SQL panel, the command line
and the MCP server all add that line.

A library of several tables named alone (`FROM test` for a workbook whose
sheets are `test.sheet1` and `test.sheet2`) says so in place of DuckDB's own
error: **test is a library, not a table. Name one of its tables, for example
test.sheet1.**

## When a library connects

Starting Octa, reopening the last session, opening the SQL panel and opening
an editor reach nothing. A library is reached when a query that uses it runs
(Run or Explain), on **Test connection**, or when you open it in the
workspace list, and only the tables a query names are fetched.

## Browsing a library

Open a library with its triangle: a database lists its schemas, a schema its
tables, the way the **Databases** sidebar does, from the same listing, so what
is open there shows at once. A cloud folder lists through the **Cloud**
sidebar; a folder, DuckDB, SQLite or workbook file lists from disk. Click a
table for its columns in the **Inspector**. A failure shows why (selectable)
and the next try starts again; a connection that needs a browser sign-in
shows **Sign in**.

## The Libraries button

Library names work only while **Libraries**, beside **Run on**, is on.
Switching it on sets **Run on** to **Local DuckDB**; picking a server switches
it off. It starts off in every new SQL tab. Off, the libraries stay listed but
greyed, and a query naming one is not run: the editor says which library and
how to switch it on. Run or Insert in the Inspector on a library's table
switches it on. The command line and MCP always use libraries.

## Two libraries, one source

Before a query uses two or more libraries of one database connection, one
cloud connection, or folders where one holds the other, Run asks first: each
table is copied here and joined in Octa, while running the query on that
server is usually faster. **Run anyway** runs it; **Don't ask again** turns
the question off (Settings > SQL > Libraries turns it back on).

## Read live, or fetched

PostgreSQL, Redshift, YugabyteDB and MySQL connections, DuckDB and SQLite
files, and local Parquet, CSV and JSON files are read live. Every other engine, cloud objects,
Delta, Iceberg and Lance tables and local formats DuckDB cannot read are
**fetched** the first time a query
names a table: only the columns the query uses travel, with the conditions its
WHERE puts on that table alone (text only for `=`, `IN` and `LIKE`), and a
LIMIT for a plain read. Octa runs the whole query again on what came back, so
the answer never changes. A fetch holds at most as many rows as the **Initial-load
row cap** (cloud files other than Delta, Iceberg and Lance tables have no such
limit), and the tab says when a table was cut; **Fetch all rows** on the library
lifts that.

## Counting and grouping run on the server

A SELECT that only counts and groups one fetched table (`count`, `sum`, `avg`,
`min`, `max` of its columns, grouped by columns, with a WHERE Octa can send)
runs on that table's own server, wherever it stands in the query, and only its
result comes back. HAVING, ORDER BY, LIMIT and window functions then run in
Octa over the groups, so the answer is the one DuckDB would give. The server
counts every row, so the row cap does not apply, and a table every SELECT of
which ran on its server is not fetched at all. The status bar says which
tables were grouped there; **Explain** shows the plan over their answers.

It stays in Octa wherever a server could answer differently: a sort by text or
`min`/`max` of text (every server sorts text its own way; a LIMIT goes along
only after an order by numbers, dates or counts), text on SQL Server (it
ignores trailing spaces), a comparison of a fixed-width `CHAR` column or of a
date, any other function around the counts, `FILTER`, `ROLLUP`, `GROUP BY ALL`,
or a reference to the query around it. A server that refuses the grouped query
gets the plain fetch instead.

A fetched table is reused when it holds everything the next query needs and
its source says it has not changed (a Delta, Iceberg or Lance table by its
log). SAP HANA tells when the user may read `SYS.M_TABLE_STATISTICS`. Where a
source cannot tell (Oracle, Trino, Athena, CockroachDB and the document stores), **Settings > SQL > Libraries > Keep a fetched table for minutes**
decides, 0 by default. **Refresh** next to a fetched table drops its copy.

Fetched tables are Parquet files in the **Folder for fetched tables**
(default `cache/library` in the settings folder), limited to 1 GB by default.
They are deleted when Octa closes unless **Keep fetched tables when Octa
closes** (Settings > SQL > Libraries) is on, with or without **Reopen last
session**. Octa deletes only files it wrote there.

On the command line: `octa --list-libraries`, `--add-library`,
`--remove-library`, `--test-library`, and `octa --sql -q '...'` with no file.
Over MCP: `list_libraries`, and `run_sql` knows every library.
"#;

pub const ARCHIVE_VIEWER: &str = r#"# Archive Viewer

Open `.zip`, `.tar`, or `.tgz` files to see their contents listed as
a regular table.

Columns: `path`, `size_bytes`, `compressed_bytes` (null for tar),
`mtime`, `is_dir`, `type` (file extension hint).

## Opening an entry

An action bar above the table shows when the active tab is an
archive. Select any row and click **Open selected entry**. The entry
is extracted into a tempfile and opened as a new tab via the normal
file-open path -- every format reader Octa knows about works (CSV,
JSON, Parquet, ...).

Directory rows can't be opened (the button is greyed for them).
The tempfile lives until the OS cleans /tmp.

## Supported / unsupported

Supported extensions: .zip, .tar, .tgz.

Not auto-routed: .tar.gz (would collide with .csv.gz etc). Rename to
.tgz or open via "All files" in the picker. .tar.bz2 and .7z aren't
supported.

The reader is read-only -- there is no "save to archive" gesture.
"#;

pub const PARSE_IN_NEW_TAB: &str = r#"# Parse in New Tab

Take part of the table you are looking at and re-read it as a different
format, in its own tab. Useful when a cell holds a JSON document, a
column holds YAML fragments, or you want to see the whole table as
Markdown without writing a file first.

**Edit > Parse in new tab** offers four scopes:

- **Cell**: the cell under the cursor, verbatim.
- **Row**: the selected row.
- **Column**: the selected column.
- **Whole table**: everything.

Then pick the format to parse it AS: JSON, JSON Lines, YAML, TOML, XML,
CSV, TSV, Markdown or Plain Text. The list stops there on purpose -
parsing arbitrary cell content as Parquet or Excel would need binary
bytes and produce noise.

## What actually happens

Cell, Row and Column build a small table of their own first, keeping the
source column names as headers, and that is what gets written out and
re-read. So a row parsed as JSON comes back as an object with your
column names as keys, not as a bare list of values. Plain Text is the
exception: it is passed through verbatim.

The result is written to a temporary file and opened through the normal
reader for the format you picked, so it behaves like any other tab -
same view modes, same SQL panel, same export. Its **source path is
cleared**, so saving asks where to put it and can never overwrite the
file you started from.

## When the parse fails

If the text is not valid in the format you chose, the tab opens in the
Raw view with a banner saying so, rather than showing nothing. That is
usually the fastest way to see which line is malformed.
"#;

pub const DAMAGED_FILES: &str = r#"# Damaged Files

A download that broke off, a disk with a bad spot or a copy that ran out of
space leaves a file that is not all there. Octa opens what it can still read
and says so in a banner over the table. Read it before you save over the file:
what is missing from the table is missing from the saved file too.

A file too damaged to open is refused with **This file is damaged or
incomplete**, followed by what the reader stumbled over.

## What the banner says

- **This file ends too early**: the file stops before its own end. A table,
  tag, message or statement is still open, or a database is smaller than it
  says it is.
- **This file says it holds so many rows, but fewer could be read**: Parquet,
  ORC and SPSS files state their number of rows.
- **Some entries in this file are damaged**: messages or contacts of a mail
  file that could not be read. The others are there.
- **Its checksums do not match its contents**: the contents changed since the
  file was written. Do not trust the values. Excel workbooks carry checksums,
  and so do many Parquet files.
- **Some characters in this file are damaged**: bytes that are no text, shown
  as a question mark in a diamond.
- **A quotation mark is never closed**: everything after it became one value,
  as in Excel. Go to that line in the **Raw** view and close or delete it.
- **The last row has fewer values than the others**: a CSV that ends in the
  middle of a row, often a download that stopped early.

## What nobody can notice

A file without checksums cannot give away a changed value. When a 1 in a CSV
becomes a 3, the 3 looks like any other number, to Octa and to every other
program. A CSV cut exactly between two rows looks whole too, and so does a cut
text, YAML, TOML or log file. If a file matters, compare it with the original,
for example with **Analyse > Compare folders...**.

A CSV with more rows than the initial-load limit is not checked at its end,
because the end is not read yet.

The command line prints the same sentences as a warning, the MCP tools return
them as `damage_note`, and **Batch convert** names them per file in its report.
"#;

pub const PROTECTED_FILES: &str = r#"# Password-Protected Files

A protected file is not a corrupt file, it is a locked one. Octa opens and
writes **encrypted zips**. It also recognises password-protected workbooks but
cannot open one yet: see the end of this page.

A Microsoft Access database (`.accdb`) with a database password opens
through the same prompt, read-only like every Access file. Nothing is
decrypted to disk. The command line and the MCP server read the password
from the environment variable `OCTA_ACCESS_PASSWORD`.

## Saving with a password

**File > Save with password** writes the table into a new password-protected
zip. Pick the file name as in Save as (`report.csv`), then type the
passphrase twice. Only a zip is written, and the window says so every time:
the file on disk is `report.csv.zip`, holding `report.csv`, encrypted with
AES-256. Octa opens it (File > Open); so do 7-Zip (Windows) and Keka (Mac).
The zip tools built into Windows and Mac cannot, so a double-click will not
work. Tick **Remember** to keep the passphrase in this computer's keychain
(without one, in settings.toml as plain text); otherwise it is stored nowhere.

## Detection comes first

Whether a file is protected is readable WITHOUT the passphrase: a flag in
a zip's central directory, the first eight bytes of a workbook. So a file
that needs nothing is never interrupted by a prompt.

## The prompt

Opening a protected file raises a small window naming the file, with a
passphrase field, a **Remember this passphrase** box, and Open and
Cancel. Enter opens it.

A rejected passphrase clears the field, says so in text you can select
and copy, and asks again. The message never repeats what you tried.

## Remembering

Ticking the box stores the passphrase in your operating system's keyring,
keyed by the file's full path, so two files with the same name in
different folders are different secrets. On a computer without a
keyring it is written to settings.toml as plain text instead, so leave the
box unticked there if others can read that file. A stored passphrase that stops working falls through to
the prompt rather than failing with a message about a secret you had
forgotten existed.

## Editing and saving

Edit the table as usual and press **Ctrl+S**: Octa writes your changes
back into the same encrypted zip, with the same passphrase. Any other
entries in the zip are copied across untouched, still encrypted.

The plain copy Octa works on lives in a private temporary folder only
your user account can open. It is removed when you close the tab, when
Octa exits, and, after a crash, the next time Octa starts.

**Save As** to another file writes a plain, unprotected file, and the
tab moves to it: from then on Ctrl+S writes that file, not the zip.

If writing back into the zip fails, the status bar names the zip and the
reason, and the tab stays unsaved, so closing it asks first, and Save
there leaves the tab open while the zip still cannot be written.

Earlier versions and backups are kept of the zip file itself, never of
the plain copy.

## Where a passphrase is never written

- Not in settings.toml, only the OS keyring, and only if you asked.
- Not in the tabs Octa reopens at the next start: a protected tab is
  remembered as its zip and asks for the passphrase again.
- Not in any error. The decryption paths report THAT a passphrase was
  rejected, never what was tried.
- Not in a debug report: the redactor masks anything after a password or
  passphrase label, as a second lock on the same door.

## Protected workbooks

Opening one says it is password-protected rather than reporting a
corrupt file, but Octa cannot decrypt it.

That is a dependency problem, not a feature one. The one maintained
pure-Rust crate for ECMA-376 agile encryption pins a version of its XML
parser that carries two advisories, and the vulnerable code runs on XML
read out of the workbook being opened, which is a file someone else sent
you. Shipping a known denial of service to read a locked spreadsheet is
a bad trade, so the dependency was dropped. It returns when that pin
moves.

To read one now, open it in Excel or LibreOffice and save an
unprotected copy.

## Limits

Encrypted zips only. Save writes back into the zip you opened; a copy
saved with Save As is plain, so a passphrase never silently travels with
it. The first readable table in the archive is opened; an archive of
several tables is not yet offered as a listing. Archives (.zip, .tar,
.tgz, .tar.gz) and compressed files (.gz, .zst) inside an encrypted zip
are not opened, since opening one would write its contents outside the
private folder.
"#;

pub const TAB_MEMORY: &str = r#"# Tab Memory

Octa keeps every open tab's rows in memory, and nothing on screen says
which of eleven tabs is the one holding two gigabytes.

**Data > Tab memory...** lists every open tab with its row count and an
estimated size, plus a total. The shortcut ships unbound; bind one under
**Settings > Shortcuts**.

## The numbers are estimates

An exact figure is not observable from inside the process: a string may
hold more capacity than its length, the allocator pads, and a hash map
keeps spare buckets it does not publish. A precise-looking total would
be a lie with decimals on it.

They are good for comparison, which is the question being asked. The
estimate counts the cells and their text, the pending-edit overlay, the
marks, the column metadata and **both undo stacks**. The undo stacks
matter: a column type conversion snapshots the whole column twice, so a
tab that feels idle can hold two extra copies of a column.

## Unloading

**Unload** drops that tab's rows. The tab stays, keeping its name, its
file, its view mode and its view state, and the file is read again the
moment you select the tab.

Unloading is refused, not warned about, when it would lose data:

- The tab has **unsaved changes** - edits live only in memory.
- The tab has **no file behind it** - a new table, a SQL result, a chart
  tab or a paste has nothing to read back.

The button is disabled in both cases and explains which one applies.
"#;

pub const LOAD_WHOLE_TABLE: &str = r#"# Load Whole Table

A tab does not always hold every row of its source:

- A **database table** opens one page at a time. How big a page is comes from
  **Settings > Performance > Live database page size**, and scrolling to the
  bottom fetches the next one.
- A **file** stops at **Initial-load row cap** in the same section.

Whatever works on the tab's rows, such as Summary, Value frequency, a chart or
the relationship map, then sees only those rows. **Data > Load whole table...**
fetches the rest.

## How it works

1. Octa counts first. For a database it asks the server with one
   `SELECT COUNT(*)`, which reads no rows. A file that knows its own size
   (Parquet, for example) says so straight away. A CSV cannot know without
   reading all of it, and the dialog says that instead of guessing.
2. The dialog shows how many rows the source has and how many the tab holds
   now. Nothing is downloaded until you click **Load all**.
3. The rest arrives in large batches. The status bar shows the progress and a
   **Cancel** button. Cancelling keeps every row that already arrived, and the
   tab can still scroll for more later.

While a whole table loads, Octa does not drop rows from the start of the tab
to save memory, as it otherwise does past three million rows. You asked for
all of them.

## Where to find it

- **Data > Load whole table...**
- Right-click a tab, then **Load whole table...**
- A keyboard shortcut you can set under **Settings > Shortcuts** (none by
  default).

The entry is greyed out when the tab already holds every row.

## Good to know

- A large table takes time and memory. The count in the dialog is there so
  you know what you are asking for.
- A database tab stays a database tab. Edits and **Save** still write back to
  the server exactly as before.
- Another database read already running (opening a table, the next page)
  has to finish first. The dialog says so.
"#;

pub const LARGE_FILES: &str = r#"# Large Files

Large-file mode opens a file read-only, keeps its rows on disk and fetches only
what is on screen. That is the whole trade: every row of a file far bigger than
memory is reachable, and in exchange the tab cannot be edited. Everything that
changes data is off, and everything that works on "the table" works on the one
page of rows on screen.

## Ordinary open or large-file mode

An ordinary open reads the first rows into memory (up to **Settings >
Performance > Initial-load row cap**, 2,000,000 by default) and streams more in
as you scroll down. Large-file mode keeps the rows on disk and holds one page of
2,000 rows at a time.

| Feature | Ordinary open | Large-file mode |
|---------|---------------|-----------------|
| Rows in memory | Up to the row cap, more as you scroll | One page of 2,000 rows |
| Scrolling | Through the loaded rows | Anywhere in the file |
| Editing, inserting and deleting rows and columns, undo | Yes | No, read-only |
| Colour marks, conditional formatting, validation, find and replace | Yes | No |
| Change type, Detect dates, Use as header, column tools | Yes | No |
| Search box | Filters or highlights the loaded rows | Filters the whole file once typing pauses; no highlighting |
| Column Filter, Filter by value | Yes | Filter the whole file; their value lists count the whole file |
| Filter to marked | Yes | No marks in this mode |
| Ask (plain-language filter) | Yes | Filters the whole file |
| Sort by a column header | The loaded rows | The whole file, letter by letter |
| Sort by columns... (several keys) | Yes | Reorders only the rows on screen |
| SQL panel | `data` is the loaded rows | `data` is the whole file, read in place |
| Summary, Chart, Value frequency and other analyses | The loaded rows | The page on screen; the result says so |
| Find duplicates | Every mode | Highlight and New tab, on the page |
| Split into files, Write table to database | Yes | Refused, they would write one page |
| Save As | The loaded rows, asks first when partly loaded | The whole file, or what its filters keep |
| Header row suggestion | Yes | No |
| Assistant | Sees the loaded table | Told the real row count; reads the file |
| Memory | Grows with the rows loaded | About one page |

**To work with every row** of a large file, use the SQL panel: on a large-file
tab its `data` is the whole file, scanned where it lies rather than copied, so
`SELECT state, count(*) FROM data GROUP BY state` counts every row, and the
result can be written out as a new file. A query over the whole file takes
about as long as reading the file once (a second or two for a 5 GB CSV already
in the disk cache), and it runs in the background. A query that returns millions
of rows is collected in full before its first page shows, so give it a `LIMIT`
or an aggregate. On the command line, `octa --sql FILE --query '...' --stream`
does the same.

## Big files opened the ordinary way

A file below the large-file threshold opens the ordinary way, however many rows
it has. For any file over 8 MB, the reading and the preparation that follows
(whitespace trim, header cleaning, numbers, and dates when switched on) run in
the background, so the window keeps responding while the **Loading file...**
spinner turns. One setting changes that, and it is off by default; ticking it
opens a warning saying what follows.

**Settings > Opening files > Detect dates on load.** Every text column is
checked for dates before the file shows. A column is ruled out on its first
thousand values, but every value of a column that looks like dates is read and
converted: three to four seconds per date column at five million rows, added to
the opening time. The window keeps responding. Leave it off for large files and
run **Columns > Detect dates** on the table that needs it; that runs in the
background too, and one Ctrl+Z undoes it.

**Settings > Table View > Cell line breaks** cost little on a big table: a row's
height is measured when it first comes into view, and until then it counts as
one line. On rows of several lines the scrollbar therefore settles as you
scroll.

**Also slow on millions of rows.** These run in the background, so the window
keeps responding, but they take a while and keep the tab read-only meanwhile:

- **Opening the SQL panel** copies the loaded rows into the panel's database,
  about a second per million rows; a Run copies them again only when the table
  changed since. In large-file mode `data` reads the file in place and nothing
  is copied.
- **Answering the date or number question** converts the column, about a
  second per five million rows.
- **Save and Save As** of a big table (Help: **Saving**).

The memory figure in the tab name's tooltip is worked out from a sample of at
most 10,000 rows, so hovering a tab costs nothing at any size.

**Save As on a large-file tab** writes the whole file, not the page on screen,
in the order the view is sorted by; with a search or column filter active it
can write just the rows that filter keeps. DuckDB reads the file and writes the
new one in the background, and the new file appears only once it is complete.
The target can be CSV, TSV, Parquet, JSON or JSON Lines; Save As cannot write
over the file the tab is reading, and Save does nothing, as nothing in the tab
can be changed.

## If it freezes or Octa closes

- **The table shows, then the window stops responding and Octa disappears**
  without a crash report: the loaded rows did not fit in memory. On Linux,
  `journalctl -k` shows `Out of memory: Killed process ... (octa)`. Five
  million rows of an 18-column CSV take about 5 GB, so lower the row cap in
  **Settings > Performance**, or open the file in large-file mode.
- **Opening takes much longer than reading the file should**: Detect dates on
  load is on, or the row cap was raised. A file far bigger than memory is better
  opened in large-file mode.
- **Date columns arrive as text**: that is the default. Use **Columns > Detect
  dates**, or **Change type** for one column.
- **A feature does nothing in large-file mode**: see the table above.

## How the mode works

**When it happens.** Octa decides for you, when you open the file the ordinary
way. There is no separate command for it. The mode kicks in for files of at
least 2 GB. A Parquet file is measured by the larger of its size on disk and
the size of its data once decompressed, which its footer states without being
read, so a small file that expands to gigabytes is caught too; a CSV states
nothing, so its size on disk counts. The row count never decides on its own: an
ordinary open loads the first rows and streams the rest in as you scroll. The
threshold lives under **Settings > Performance**. A dialog explains the
trade and offers to open the file the ordinary way instead; tick **Do not show
this again** to skip it in future, and turn the question back on under
**Settings > Opening files > Explain large-file mode before opening**.

**Conversion.** Parquet, CSV, TSV and JSON are read where they lie. Any other
format is converted to a temporary Parquet file first, which costs about what
opening it normally costs plus similar free disk space, and can be cancelled
while it runs. The dialog says which case you are in before you commit.

**What the tab looks like.** A banner says the mode is on. Row numbers are the
file's real positions, so scrolling into the middle of a forty million row file
shows row 20,000,001. Sorting a column asks the file for that column in order.
Typing in the search box becomes a condition applied to the file, once the
typing settles: re-running a count over a file this size on every keystroke
would lock the window. Column Filter and Filter by value work the same way: the
ticked values join that condition, so they keep every matching row of the file,
exactly the rows an ordinary tab would keep, and their value lists are counted
over the whole file in the background. The comparisons the Ask box makes
(`amount > 1000`) join the same condition and keep exactly the rows they would
keep in an ordinary tab. A column of lists, structs or binary data cannot be
matched in a query; its filter is left out and the status bar says so.

**Getting around.** The scrollbar spans the whole file, so dragging it lands
anywhere in it directly, and jump-to-first-row / jump-to-last-row mean the
file's first and last row. The mouse wheel moves within the loaded window and
steps it a page at a time at the edges.

**Why it is read-only.** Three reasons stack up. The rows on screen are one
page fetched by a query, and scrolling replaces that page wholesale, so an edit
written into it would vanish when the window moved. There is no row identity: a
SQLite or DuckDB tab is editable because every row carries a rowid, so saving
becomes an UPDATE for that rowid, and a Parquet or CSV scan has no such column
at all. And the files cannot be patched in place anyway - Parquet is columnar
and compressed per row group, so one cell means rewriting the file, and in a
CSV a longer value shifts every byte after it. To change a large file, query it
in the SQL panel on the tab, where `data` is the whole file, and write the result
out as a new file.

**The assistant sees the file, not the page.** A large-file tab holds one
2,000-row page, so the assistant is told the file's real row count plus which
rows are on screen, and a tool asked for "the open tab" reads the file from
disk instead of the page. Without that, **Explain this file** would describe
2,000 rows of a billion-row file and never say it was looking at a slice.

**Nothing holds up the window.** Opening the file (which counts its rows), every
page while you scroll or jump, and every new sort or filter are read on a
background thread: **Reading the file...** shows in the status bar and the rows
on screen stay until the new ones arrive. While one page is being read the
newest request waits for it, so dragging the scrollbar reads one page at a time.
A deep position in a very large CSV still takes the time to walk the file;
Parquet skips straight to it.

**Elsewhere.** `octa --sql FILE --query '...' --stream` lets DuckDB scan the
file in place, so an aggregate covers every row no matter what `--rows` says.
Other actions need the rows themselves and say so rather than ignoring the
flag.
"#;

pub const COMPRESSED_FILES: &str = r#"# Compressed Files

Octa reads gzip (`.gz`) and Zstandard (`.zst`) compressed files
transparently: open `data.csv.gz` and it decompresses to a temporary file
and loads as a normal CSV. This works everywhere a file can be opened:
the GUI, the folder sidebar, the CLI actions, and the MCP tools.

- The inner format comes from the middle extension (`.csv.gz` -> CSV,
  `.json.zst` -> JSON, and so on).
- **Saving** a compressed file recompresses it back to the original
  path with the same codec. Save as to a plain extension writes
  uncompressed.
- A decompression size cap guards against decompression bombs:
  **Settings > Performance > Decompression size cap** (default 4 GB, with
  an Unlimited override). Files that inflate past the cap are refused with
  a clear error. The command line and the MCP server use the same value,
  unless `--max-decompressed MB|unlimited` is given.
"#;

pub const DATASETS: &str = r#"# Datasets (Folder of Parts)

Many tools write a *table* as a *folder*: Spark and friends produce
`part-00000.parquet`, `part-00001.parquet`, ...; lakehouses store Delta
Lake, Apache Iceberg or Lance directories. Octa opens all of these as one
table.

- **File > Open table folder...** picks a directory. Delta Lake
  (`_delta_log/`), Iceberg (`metadata/`) and Lance (`_versions/`) directories
  load through DuckDB's extensions (installed over the network on first use,
  then cached).
- Any other directory is scanned (up to 8 levels deep) for data parts:
  Parquet, CSV/TSV, or JSON Lines. The majority family wins, and the
  matching files are read as one table; a banner lists skipped files.
- In the folder sidebar, right-click a directory and choose **Open as
  dataset...** for the same behaviour without the picker.

## Lance datasets

Lance is the one of these Octa also writes: **File -> Save As...** with a name
ending in `.lance` creates a dataset, and Save writes back to the one you opened.

- The first use downloads DuckDB's `lance` extension, about 100 MB, which takes
  about 300 MB on disk. It runs in the background, and the extension is cached
  afterwards.
- Every save adds a new version holding the whole table. The version before stays
  in the folder, so a failed save changes nothing, but the folder grows with each
  save. Auto-save therefore skips these tabs. Octa cannot list the versions yet,
  and it rebuilds no index built on the dataset.
- Column types are kept, including vectors, lists and structs. These show as text
  such as `[0.5, 1.5]`, which you can edit. A value that no longer fits its column
  stops the save with an error.
- Durations are written as text. Lance refuses a column name holding a dot.
- Octa will not write over a plain file or a folder holding other files.
- A dataset is a folder, so it cannot go into an encrypted zip, be uploaded to
  cloud storage in one piece, or be split by a size limit.
- A `.lance` file inside the dataset's `data` folder is one piece of the table,
  not a table. Opening one opens the dataset it belongs to.

The initial-load row cap applies as usual for very large datasets.
"#;

pub const BINARY_CELLS: &str = r#"# Binary Cells

Some cells hold raw bytes instead of text or numbers: a picture stored in a
database, a PDF, a zip. The table shows them as a short placeholder. The
viewer opens them up so you can see what is inside.

## Opening it

Right-click a binary cell and choose **View contents...**. There is also a
**View cell contents...** shortcut for the selected cell. It ships unbound;
give it a key under **Settings -> Shortcuts**.

Clicking a picture in the Notebook view opens it here too.

## What you see

Octa reads the first bytes of the cell, never a file or column name, to tell
what it holds.

- PNG, JPEG, GIF, WebP, SVG: the picture and its size in pixels. A very
  large picture is shrunk on screen only. An SVG never loads a file or web
  address it points to.
- PDF: the page count and the text of all pages.
- Zip: the files inside, with their sizes and dates. Nothing is unpacked.
- Gzip: what the data unpacks to, as text or as a hex dump. Unpacking runs
  in the background and stops only at the limit under **Settings ->
  Performance** (or never, with Unlimited ticked there).
- JSON: the text, laid out with indentation.
- Anything else: a hex dump of the first 64 KB.

Text (from a PDF, a JSON cell or unpacked gzip) shows its first 256 KB.
Save to file gets all of it.

A cell that looks like a picture but is damaged shows the reason and falls
back to the hex dump.

## Getting the bytes out

- **Save to file...** writes the cell's bytes to a file you choose. The
  suggested name carries the right extension.
- **Open in default app** writes a copy to a temporary folder and hands it to
  the program your system uses for that kind of file. The copy is deleted
  when Octa closes. Octa runs nothing itself.
"#;

pub const MAIL_FILES: &str = r#"# Mail, Calendar and Contact Files

Octa opens saved mail and calendars as tables, read only:

- `.eml` one saved mail, `.mbox` a whole mailbox
- `.msg` / `.oft` one item saved from Outlook, `.pst` a whole Outlook mailbox,
  `.olm` an Outlook for Mac export
- `.ics` / `.vcs` calendars, `.vcf` contacts

Every file becomes one table per kind of item it holds: **Mail**, **Calendar**,
**Contacts**, **Tasks**, **Notes**, plus **Attachments**. Mailboxes with folders
(`.pst`, `.olm`) have a `folder` column with the path, like `Inbox/Projects`.
Several recipients, addresses or phone numbers share one cell, joined with `; `.

**Attachments** link to their mail through `mail_id`, the mail's row number in
the Mail table. The `content` cell holds the file itself: right-click it and
choose **View contents...** to preview, save or open it.

Bodies are plain text; an HTML-only mail is turned into text, and an old Outlook
body stored only as RTF stays empty. Times are shown as written. A recurring
event is one row with its rule as text.

One item (`.eml`, `.msg`) opens all its tables at once. A mailbox (`.mbox`,
`.pst`, `.olm`) opens the table picker with counts, like a database. A calendar
or address book opens directly.

Not supported: `.ost` / `.nst` (export a `.pst` from Outlook instead), `.pab`
and `.nk2`.
"#;
