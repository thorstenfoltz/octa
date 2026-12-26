# Keyboard Shortcuts

Every action below is remappable under **Settings → Shortcuts**.
The bindings shown are the defaults shipped with Octa.

Click **Record** on a row and press the combination you want. While Octa waits
for that press the keys do nothing else, so recording <kbd>Ctrl</kbd>+<kbd>S</kbd>
records it rather than saving the file. <kbd>Esc</kbd> stops recording.

Two actions can never share a combination. If the one you press is already
taken, Octa names the action holding it and offers **Take it over**: the key
moves to the action you are recording, and the previous owner is left unbound
(it shows `(none)` and you can record a new key for it). Nothing is written
until you click **Apply**, so **Cancel** still discards the whole lot.

## File operations

| Action                        | Default                                       | Notes                                                                                                                                                               |
|-------------------------------|-----------------------------------------------|---------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| New file                      | <kbd>Ctrl</kbd>+<kbd>N</kbd>                  | Open an empty scratch tab.                                                                                                                                          |
| New table...                  | *(unbound)*                                   | Blank editable grid in a new tab; pick columns and rows first. See [Starting from nothing](../usage/editing.md#starting-from-nothing).                              |
| Open file                     | <kbd>Ctrl</kbd>+<kbd>O</kbd>                  | File picker (multi-select supported).                                                                                                                               |
| Save file                     | <kbd>Ctrl</kbd>+<kbd>S</kbd>                  | Write back to the original path.                                                                                                                                    |
| Save file as…                 | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>S</kbd> | New path + optional new format.                                                                                                                                     |
| Save with password…           | *(unbound)*                                   | Save the table inside a password-protected zip. See [Password-protected files](../usage/protected-files.md).                                                        |
| Save to cloud/SFTP…           | *(unbound)*                                   | Write the table as a file into a bucket, an SFTP server or a WebDAV folder. See [Cloud Storage](../usage/cloud-storage.md#save-an-open-table-to-the-cloud-or-sftp). |
| Save to database…             | *(unbound)*                                   | Write the open table into a live connection or a DuckDB / SQLite file. See [Database Connections](../usage/database-connections.md).                                |
| Save database changes as SQL… | *(unbound)*                                   | Render a database tab's pending edits as a reviewable script instead of applying them. See [Database Connections](../usage/database-connections.md).                |
| Export workbook…              | *(unbound)*                                   | Write several open tabs into one `.xlsx`, one sheet per tab. See [Saving](../usage/saving.md).                                                                      |
| Open URL…                     | *(unbound)*                                   | Open an `http(s)://` or cloud address as a file. See [Cloud Storage](../usage/cloud-storage.md).                                                                    |
| Open API endpoint…            | *(unbound)*                                   | Read a saved REST/JSON endpoint as a table. See [API Endpoints](../usage/api-endpoints.md).                                                                         |
| Export schema…                | <kbd>F7</kbd>                                 | Open the Schema Export dialog with all ten targets. See [Schema Export](../usage/schema-export.md).                                                                 |
| Refresh tab                   | <kbd>Ctrl</kbd>+<kbd>R</kbd>                  | Reads the tab's source again, into the same tab or a new one. See [Refresh a Tab](../usage/refresh-tab.md).                                                         |
| Close current tab             | <kbd>Ctrl</kbd>+<kbd>W</kbd>                  | Prompts when there are unsaved changes.                                                                                                                             |
| Reopen last closed tab        | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>T</kbd> | Walks back through the last 10 closed tabs.                                                                                                                         |
| Quit application              | <kbd>Ctrl</kbd>+<kbd>Q</kbd>                  | Prompts when any tab has unsaved changes.                                                                                                                           |
| Open table folder             | *(unbound)*                                   | Open a Delta / Iceberg / Lance / dataset directory as one table. See [Supported Formats](../getting-started/supported-formats.md).                                  |
| Export to PDF...              | *(unbound)*                                   | Render the table to a paginated PDF. See [PDF Export](../usage/pdf-export.md).                                                                                      |
| Open directory...             | *(unbound)*                                   | Show a folder in the sidebar tree and open files straight from it.                                                                                                  |
| Clear recent files            | *(unbound)*                                   | Empty **File -> Recent files**. The files themselves are not touched.                                                                                               |
| Close directory               | *(unbound)*                                   | Close the folder shown in the sidebar.                                                                                                                              |

## Tabs

| Action                 | Default                                         | Notes                                                                                                                      |
|------------------------|-------------------------------------------------|----------------------------------------------------------------------------------------------------------------------------|
| Next tab               | <kbd>Ctrl</kbd>+<kbd>Tab</kbd>                  | Wraps to first.                                                                                                            |
| Previous tab           | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Tab</kbd> | Wraps to last.                                                                                                             |
| Rename tab…            | <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>T</kbd>     | Display name only; the file path is unchanged. Also tab right-click.                                                       |
| New tab group…         | *(unbound)*                                     | Put the active tab, or the Ctrl-click selection, into a new named and coloured group. Also tab right-click **New group…**. |
| Next tab colour        | *(unbound)*                                     | Gives the active tab the next of the twelve colours, none after the last. Tab right-click **Colour** picks one.            |
| Ungroup tabs           | *(unbound)*                                     | Dissolve the active tab's group. Its tabs stay open. Also the group chip's right-click **Ungroup**.                        |
| Tile tabs side by side | *(unbound)*                                     | Tile the Ctrl-click selection plus the active tab as columns. Also **View**, **Tile tabs**.                                |
| Tile tabs stacked      | *(unbound)*                                     | Tile the Ctrl-click selection plus the active tab as rows. Also **View**, **Tile tabs**.                                   |
| Tile tabs in a grid    | *(unbound)*                                     | Tile the Ctrl-click selection plus the active tab in a grid. Also **View**, **Tile tabs**.                                 |
| Untile tabs            | *(unbound)*                                     | Dissolve the active tab's tile set. Its tabs stay open. Also **View**, **Untile**.                                         |

## Search

| Action                                     | Default                                       | Notes                                                                                                                 |
|--------------------------------------------|-----------------------------------------------|-----------------------------------------------------------------------------------------------------------------------|
| Focus search box                           | <kbd>Ctrl</kbd>+<kbd>F</kbd>                  | Filter the table in real time. In the SQL editor, its find box.                                                       |
| Toggle find & replace                      | <kbd>Ctrl</kbd>+<kbd>H</kbd>                  | Find & Replace box over the view, apart from the search box. In the SQL editor, the editor's own box.                 |
| Filter by value or shape...                | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>F</kbd> | Per-column value or shape filter. See [Column Filter](../usage/search-and-filter.md#column-filter).                   |
| Open multi-search panel                    | <kbd>F6</kbd>                                 | Cross-tab + directory grep with a docked result list. See [Multi-search](../usage/search-and-filter.md#multi-search). |
| Run inventory on expanded cloud connection | *(unbound)*                                   | Lists the objects under the expanded cloud prefix as a table. See [Cloud Inventory](../usage/cloud-inventory.md).     |

## Navigation in the table

| Action                        | Default                                       | Notes                                                      |
|-------------------------------|-----------------------------------------------|------------------------------------------------------------|
| Go to cell (focus nav input)  | <kbd>Ctrl</kbd>+<kbd>G</kbd>                  | Status-bar field accepts `R5:C3`, row #, column name.      |
| Jump to first row             | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>↑</kbd> |                                                            |
| Jump to last row              | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>↓</kbd> |                                                            |
| Jump to first column          | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>←</kbd> |                                                            |
| Jump to last column           | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>→</kbd> |                                                            |
| Scroll up one page            | <kbd>Ctrl</kbd>+<kbd>PgUp</kbd>               | Advances selection by one visible page; spreadsheet-style. |
| Scroll down one page          | <kbd>Ctrl</kbd>+<kbd>PgDn</kbd>               | Mirror of **Scroll up one page** in the other direction.   |
| Add bookmark...               | <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>B</kbd>   | Names the current selection as a session bookmark.         |
| Jump to next flagged cell     | <kbd>F10</kbd>                                | Steps through validation violations and detected outliers. |
| Jump to previous flagged cell | <kbd>Shift</kbd>+<kbd>F10</kbd>               | Same set, other direction. Both wrap and respect filters.  |

## Selection

| Action                        | Default                      | Notes                                                             |
|-------------------------------|------------------------------|-------------------------------------------------------------------|
| Select all rows               | <kbd>Ctrl</kbd>+<kbd>A</kbd> | Inactive when a text editor is focused (lets Ctrl+A select text). |
| Extend row selection up       | <kbd>Ctrl</kbd>+<kbd>↑</kbd> |                                                                   |
| Extend row selection down     | <kbd>Ctrl</kbd>+<kbd>↓</kbd> |                                                                   |
| Extend column selection left  | <kbd>Ctrl</kbd>+<kbd>←</kbd> |                                                                   |
| Extend column selection right | <kbd>Ctrl</kbd>+<kbd>→</kbd> |                                                                   |

**Ctrl+click a cell** toggles it in a disjoint multi-cell selection.
Mark / Copy / Cut then operate on every selected cell, following the
same precedence Ctrl+M uses from the keyboard.

## Editing

| Action                    | Default                                           | Notes                                                                                         |
|---------------------------|---------------------------------------------------|-----------------------------------------------------------------------------------------------|
| Edit current cell         | <kbd>F2</kbd>                                     | Same as double-clicking.                                                                      |
| Insert row below          | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Enter</kbd> | New empty row.                                                                                |
| Duplicate selected row(s) | <kbd>Ctrl</kbd>+<kbd>D</kbd>                      | Copies the selected row(s) immediately below.                                                 |
| Delete selected row(s)    | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>K</kbd>     |                                                                                               |
| Number format...          | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>N</kbd>     | Per-column number formatting dialog.                                                          |
| Fill series...            | *(unbound)*                                       | Fill the selected cells with a series. See [Editing](../usage/editing.md#fill-with-a-series). |
| Undo last change          | <kbd>Ctrl</kbd>+<kbd>Z</kbd>                      | Covers cell edits, structural changes, marks.                                                 |
| Redo last undone change   | <kbd>Ctrl</kbd>+<kbd>Y</kbd>                      |                                                                                               |
| Insert column...          | *(unbound)*                                       | Add a column right of the selected one, empty or filled by a formula.                         |
| Delete columns...         | *(unbound)*                                       | Tick the columns to delete. The selected one is ticked already.                               |
| Move column left          | *(unbound)*                                       | The selected cell's column, one place to the left.                                            |
| Move column right         | *(unbound)*                                       | The same, one place to the right.                                                             |
| Sort columns A -> Z       | *(unbound)*                                       | Put the columns in the order of their names.                                                  |
| Sort columns Z -> A       | *(unbound)*                                       | The same, from the end of the alphabet.                                                       |
| Detect dates              | *(unbound)*                                       | Turn text columns that hold only dates into date columns.                                     |
| Move row up               | *(unbound)*                                       | The selected cell's row, one place up.                                                        |
| Move row down             | *(unbound)*                                       | The same, one place down.                                                                     |
| Sort rows A -> Z          | *(unbound)*                                       | Sort by the selected cell's column. See [Table View](../usage/table-view.md).                 |
| Sort rows Z -> A          | *(unbound)*                                       | The same, in descending order.                                                                |
| First row is header       | *(unbound)*                                       | Use the first row as column names, or turn the names back into a row.                         |
| Discard all edits         | *(unbound)*                                       | Go back to the values the file was read with.                                                 |

## Clipboard

| Action                        | Default                                       | Notes                                                                                                   |
|-------------------------------|-----------------------------------------------|---------------------------------------------------------------------------------------------------------|
| Copy selection                | <kbd>Ctrl</kbd>+<kbd>C</kbd>                  | TSV format on the clipboard.                                                                            |
| Cut selection                 | <kbd>Ctrl</kbd>+<kbd>X</kbd>                  | Copies, then clears the cells.                                                                          |
| Paste                         | <kbd>Ctrl</kbd>+<kbd>V</kbd>                  | Splits on tabs + newlines.                                                                              |
| Copy as Markdown table        | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>B</kbd> | GitHub-flavoured Markdown table of the selection.                                                       |
| Copy as IN list               | *(unbound)*                                   | Copies the selected values as a SQL list, `('A-17', 'B-22')`. See [Table View](../usage/table-view.md). |
| Copy as JSON                  | *(unbound)*                                   | JSON array of objects, one per row, keyed by column name. See [Table View](../usage/table-view.md).     |
| Copy as SQL INSERT statements | *(unbound)*                                   | One INSERT statement per row. See [Table View](../usage/table-view.md).                                 |

## Marking

| Action                          | Default                                     | Notes                                                      |
|---------------------------------|---------------------------------------------|------------------------------------------------------------|
| Mark selection (default colour) | <kbd>Ctrl</kbd>+<kbd>M</kbd>                | Colour is **Settings → Table View → Default mark colour**. |
| Filter to marked                | <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>M</kbd> | Keep only marked rows/columns; press again to clear.       |
| Clear mark                      | *(unbound)*                                 | Take the colour off the selection.                         |
| Clear all marks                 | *(unbound)*                                 | Take every colour mark off the table.                      |

## Text-case

| Action                   | Default                                     | Notes                                                       |
|--------------------------|---------------------------------------------|-------------------------------------------------------------|
| Uppercase selected cells | <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>U</kbd> | Also works on TextEdit selections (SQL editor, raw editor). |
| Lowercase selected cells | <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>L</kbd> |                                                             |

## Zoom

| Action     | Default                      | Notes                                                                                                             |
|------------|------------------------------|-------------------------------------------------------------------------------------------------------------------|
| Zoom in    | <kbd>Ctrl</kbd>+<kbd>+</kbd> | One step, 5% unless changed under [Settings > Appearance > Zoom step](settings.md#appearance); 25% to 500% range. |
| Zoom out   | <kbd>Ctrl</kbd>+<kbd>-</kbd> |                                                                                                                   |
| Reset zoom | <kbd>Ctrl</kbd>+<kbd>0</kbd> | Back to 100%.                                                                                                     |

## View

| Action                            | Default                                       | Notes                                                                                                                                       |
|-----------------------------------|-----------------------------------------------|---------------------------------------------------------------------------------------------------------------------------------------------|
| Cycle view mode                   | <kbd>F4</kbd>                                 | Walks Table → Raw → Markdown → … skipping modes not applicable to the current file.                                                         |
| Graph view (JSON, YAML)           | *(unbound)*                                   | Draw the JSON or YAML file as boxes joined by lines. Same as **View → Graph**. See [Graph](../usage/view-modes/graph.md).                   |
| Toggle read-only mode             | <kbd>F8</kbd>                                 | Session-only; not persisted.                                                                                                                |
| Find a command...                 | <kbd>Ctrl</kbd>+<kbd>K</kbd>                  | Search every command by name and run it. See [Find a command](../usage/find-a-command.md).                                                  |
| Follow file                       | *(unbound)*                                   | Add the rows a program appends to a CSV, TSV, JSON Lines or log file, every second. Same as **View → Follow file**.                         |
| Toggle SQL panel                  | <kbd>Ctrl</kbd>+<kbd>J</kbd>                  | Same as **Analyse → SQL**. See [SQL panel](../usage/sql.md).                                                                                |
| Libraries...                      | *(unbound)*                                   | Settings opens on Libraries, as the SQL workspace's **+ New library...** does. See [Libraries](../usage/libraries.md).                      |
| Open chart tab                    | <kbd>F5</kbd>                                 | Open a new tab dedicated to plotting the active table. Same as **Analyse → Chart...**. See [Chart](../usage/chart.md).                      |
| Toggle chat assistant panel       | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>A</kbd> | Same as **Analyse → Assistant**. See [Chat Assistant](../usage/chatbot.md).                                                                 |
| Maximise / restore chat assistant | *(unbound)*                                   | Let the Assistant fill the window, or dock it again. Same as **Maximise** in its header.                                                    |
| Auto-fit all columns              | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>W</kbd> | Same algorithm as double-clicking a column-header seam, applied to every column.                                                            |
| Hide selected columns             | *(unbound)*                                   | Hides the selected columns, or the selected cells' columns. The data stays. See [Table view](../usage/table-view.md#hide-and-show-columns). |
| Hide selected rows                | *(unbound)*                                   | Hides the selected rows, or the selected cells' rows. The data stays.                                                                       |
| Show hidden rows                  | *(unbound)*                                   | Brings every hidden row back.                                                                                                               |
| Auto-fit all rows                 | *(unbound)*                                   | Every row takes the height its content needs; turns cell line breaks on. Same as double-clicking the `#` corner seam.                       |
| Compare selected tabs             | <kbd>F9</kbd>                                 | Requires exactly one tab to be Ctrl-clicked in the multi-selection set.                                                                     |
| Split view                        | *(unbound)*                                   | Two stacked panes over one table; fire again to close.                                                                                      |
| Split side by side                | *(unbound)*                                   | The same split, left and right instead of top and bottom.                                                                                   |
| Toggle cloud panel                | *(unbound)*                                   | Show or hide the cloud sidebar. See [Cloud Storage](../usage/cloud-storage.md).                                                             |
| Toggle databases panel            | *(unbound)*                                   | Show or hide the databases sidebar. See [Databases](../usage/database-connections.md).                                                      |
| Add split pane                    | *(unbound)*                                   | One more band, up to 6. Needs a split already showing.                                                                                      |
| Remove split pane                 | *(unbound)*                                   | One band fewer, down to two. Silent at either limit.                                                                                        |
| Show hidden columns               | *(unbound)*                                   | Brings every hidden column back.                                                                                                            |
| Table view                        | *(unbound)*                                   | The rows and columns.                                                                                                                       |
| Raw text                          | *(unbound)*                                   | The file as plain text.                                                                                                                     |
| Markdown view                     | *(unbound)*                                   | Only for Markdown files.                                                                                                                    |
| Notebook view                     | *(unbound)*                                   | Only for Jupyter notebooks.                                                                                                                 |
| EPUB reader                       | *(unbound)*                                   | Only for EPUB books.                                                                                                                        |
| Map view                          | *(unbound)*                                   | Needs coordinates or a column of countries.                                                                                                 |
| Record view                       | *(unbound)*                                   | One row at a time, as a list of fields.                                                                                                     |
| Timeline                          | *(unbound)*                                   | Needs a date or timestamp column.                                                                                                           |
| JSON tree                         | *(unbound)*                                   | Only for JSON files.                                                                                                                        |
| YAML tree                         | *(unbound)*                                   | Only for YAML files.                                                                                                                        |
| Compare with...                   | *(unbound)*                                   | Pick a second file and compare it with this one.                                                                                            |
| Show invisible characters         | *(unbound)*                                   | Marks spaces, tabs and line breaks inside text cells.                                                                                       |

## SQL panel

| Action                         | Default                                       | Notes                                                                                                                                                                                |
|--------------------------------|-----------------------------------------------|--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| Export SQL result              | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd> | Save the current SQL result to a file. No-op when no result yet.                                                                                                                     |
| Run SQL on server              | *(unbound)*                                   | Runs the editor statement on the tab's database connection instead of local DuckDB. See [Database Connections](../usage/database-connections.md).                                    |
| Comment / uncomment SQL lines  | <kbd>F12</kbd>                                | Comments or uncomments the lines the editor selection touches. See [SQL](../usage/sql.md#writing-a-query).                                                                           |
| Format SQL                     | *(unbound)*                                   | Lays out the SQL editor's query, or the marked part, in the style set under Settings -> SQL. See [SQL](../usage/sql.md#formatting-a-query).                                          |
| Use libraries in the SQL panel | *(unbound)*                                   | Switches the SQL panel's **Libraries** button: library names work in the tab's queries, which then run on Local DuckDB. See [Libraries](../usage/libraries.md#the-libraries-button). |
| Auto-fit SQL result columns    | *(unbound)*                                   | Makes every result column as wide as its name and longest loaded value need. Also the SQL panel's **Fit columns**. See [SQL](../usage/sql.md#copying-from-the-result).               |
| Explain query plan             | *(unbound)*                                   | Shows how the database would run the SQL editor's query, without running it. See [SQL](../usage/sql.md#explain-a-query).                                                             |
| New SQL editor                 | <kbd>Ctrl</kbd>+<kbd>T</kbd>                  | Opens another SQL editor beside the others, or the SQL panel when it is closed. Works while typing in the editor. See [SQL](../usage/sql.md#several-editors-side-by-side).           |
| Open SQL file...               | *(unbound)*                                   | Reads a .sql file into the SQL editor, or into a new editor beside it. See [SQL](../usage/sql.md#saving-and-opening-sql-files).                                                      |
| Save SQL file as...            | *(unbound)*                                   | Saves the SQL editor's query to a new .sql file. Ctrl+S in the editor saves to its file. See [SQL](../usage/sql.md#saving-and-opening-sql-files).                                    |

## Text editors

Several carets in the Raw, Markdown and SQL editors. See
[Typing on several lines at once](../usage/view-modes/raw-text.md#typing-on-several-lines-at-once).

| Action                          | Default                                         | Notes                     |
|---------------------------------|-------------------------------------------------|---------------------------|
| Add a caret above               | <kbd>Shift</kbd>+<kbd>Alt</kbd>+<kbd>Up</kbd>   | Same column as the caret. |
| Add a caret below               | <kbd>Shift</kbd>+<kbd>Alt</kbd>+<kbd>Down</kbd> | Same column as the caret. |
| A caret at the end of each line | <kbd>Shift</kbd>+<kbd>Alt</kbd>+<kbd>I</kbd>    | Of the marked lines.      |

The click that adds a caret is not in the Shortcuts list. It is
<kbd>Alt</kbd>+click by default (on a caret, it takes it away), and is changed
under **Settings → Search & text views → Add a caret with**. <kbd>Esc</kbd> or a
plain click goes back to one caret, and that cannot be changed.

## Dialogs

| Action                               | Default                                       | Notes                                                                                                                                                       |
|--------------------------------------|-----------------------------------------------|-------------------------------------------------------------------------------------------------------------------------------------------------------------|
| Open documentation                   | <kbd>F1</kbd>                                 | This documentation, in-app.                                                                                                                                 |
| Open settings                        | <kbd>F3</kbd>                                 |                                                                                                                                                             |
| Show column value frequency          | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>I</kbd> | Top-N values + counts for the column of the selected cell. See [Value Frequency](../usage/value-frequency.md).                                              |
| Pivot / Unpivot...                   | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd> | See [Pivot / Unpivot](../usage/pivot.md).                                                                                                                   |
| Transform column...                  | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>R</kbd> | See [Transform column](../usage/transform-column.md).                                                                                                       |
| Conditional formatting...            | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>L</kbd> | See [Conditional formatting](../usage/conditional-formatting.md).                                                                                           |
| Conditional column...                | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>J</kbd> | If / else-if / else CASE column. See [Transform column](../usage/transform-column.md).                                                                      |
| Hash columns...                      | *(unbound)*                                   | Open the Hash columns dialog: one new column holding a hash of chosen columns.                                                                              |
| Calculated column...                 | *(unbound)*                                   | Open the Calculated column dialog: a rank, running total, percent of total or change to the previous row.                                                   |
| Number bands...                      | *(unbound)*                                   | Open the Number bands dialog: numbers into bands such as 18-34, or bands back into numbers. See [Number bands](../usage/number-bands.md).                   |
| Convert units...                     | *(unbound)*                                   | Open the Convert units dialog: measurements into another unit, such as kilograms into pounds. See [Convert units](../usage/convert-units.md).               |
| Reference data...                    | *(unbound)*                                   | Open the Reference data dialog: currency at the row's date, in today's money, places and region keys. See [Reference data](../usage/reference-data.md).     |
| Classify with Jev...                 | *(unbound)*                                   | Open the Classify with Jev dialog: a category, yes/no or grade per row from TypeSafe AI. See [Classify with Jev](../usage/classify-with-jev.md).            |
| Anonymise columns...                 | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Y</kbd> | Mask / scramble sensitive columns. See [Anonymise Columns](../usage/anonymize-columns.md).                                                                  |
| Pseudonymise...                      | *(unbound)*                                   | Swap values for codes and keep the key. See [Pseudonymise Columns](../usage/pseudonymise.md).                                                               |
| Put real values back...              | *(unbound)*                                   | Turn those codes back with the key file. See [Pseudonymise Columns](../usage/pseudonymise.md#put-the-real-values-back).                                     |
| Data validation...                   | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>G</kbd> | See [Data validation](../usage/data-validation.md).                                                                                                         |
| Sort by columns...                   | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>O</kbd> | Multi-column sort.                                                                                                                                          |
| Summary tab                          | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd> | See [Summary](../usage/summary.md).                                                                                                                         |
| Data quality report...               | <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Q</kbd>   | See [Data Quality Report](../usage/data-quality-report.md).                                                                                                 |
| Rename columns…                      | <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>R</kbd>   | Bulk column rename. See [Rename columns](../usage/rename-columns.md).                                                                                       |
| Fill missing values...               | <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>I</kbd>   | See [Fill Missing Values](../usage/fill-missing-values.md).                                                                                                 |
| Change type...                       | unbound                                       | See [Change column type](../usage/change-column-type.md).                                                                                                   |
| Tab memory...                        | unbound                                       | See [Tab memory](../usage/tab-memory.md).                                                                                                                   |
| Union tables...                      | <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>N</kbd>   | Needs two open tabs. See [Union Tables](../usage/union-tables.md).                                                                                          |
| Detect outliers...                   | <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>O</kbd>   | See [Detect Outliers](../usage/detect-outliers.md).                                                                                                         |
| Detect PII...                        | <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>P</kbd>   | See [Detect PII](../usage/detect-pii.md).                                                                                                                   |
| Personal data map...                 | *(unbound)*                                   | See [Personal data map](../usage/personal-data-map.md).                                                                                                     |
| Clean-up suggestions                 | *(unbound)*                                   | Toggles the panel; opening it scans. See [Clean-up Suggestions](../usage/cleanup-suggestions.md).                                                           |
| Toggle column navigator              | *(unbound)*                                   | Docked, searchable list of columns: show, hide, freeze and reorder. See [Column Navigator](../usage/column-navigator.md).                                   |
| Toggle edit audit trail              | *(unbound)*                                   | Docked list of pending cell edits, with before/after values, jump and revert. See [Edit Audit Trail](../usage/edit-audit-trail.md).                         |
| Toggle recipe panel                  | *(unbound)*                                   | The steps done to this tab, to save as a recipe. See [Recipes](../usage/recipes.md).                                                                        |
| Apply recipe...                      | *(unbound)*                                   | Replay a saved `.ocp` recipe on the active tab. See [Recipes](../usage/recipes.md).                                                                         |
| Choose recipe ID column...           | *(unbound)*                                   | Which column names a row for recorded cell edits. See [Recipes](../usage/recipes.md).                                                                       |
| File internals...                    | *(unbound)*                                   | Physical layout of the open file. See [File Internals](../usage/file-internals.md).                                                                         |
| Compare with database or cloud...    | *(unbound)*                                   | See [Compare with Database or Cloud](../usage/compare-with-database.md).                                                                                    |
| Compare folders...                   | *(unbound)*                                   | Compare two or more folders file by file. See [Compare Folders](../usage/compare-folders.md).                                                               |
| Join key finder...                   | *(unbound)*                                   | See [Join Key Finder](../usage/join-key-finder.md).                                                                                                         |
| Join diagnostics...                  | *(unbound)*                                   | See [Join Diagnostics](../usage/join-diagnostics.md).                                                                                                       |
| Harmonise schemas...                 | *(unbound)*                                   | See [Harmonise Schemas](../usage/harmonise-schemas.md).                                                                                                     |
| Toggle Ask (plain-language filter)   | *(unbound)*                                   | Retargets the search box at a question instead of a filter.                                                                                                 |
| Find duplicate rows...               | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>D</kbd> | Key picker + highlight / new tab / filter. See [Find duplicates](../usage/editing.md#find-duplicates).                                                      |
| Find near-duplicates...              | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>U</kbd> | Fuzzy clusters (typos, spacing, word order). See [Find Near-Duplicates](../usage/find-near-duplicates.md).                                                  |
| Drop duplicate rows...               | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>H</kbd> | Find duplicates preset to drop, whole-row key. See [Find duplicates](../usage/editing.md#find-duplicates).                                                  |
| Join tables                          | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Q</kbd> | Needs two open tabs. See [Join Tables](../usage/join-tables.md).                                                                                            |
| Split into files...                  | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Z</kbd> | Writes several files by column, rows or size. See [Split into Files](../usage/partition-by-column.md).                                                      |
| Time series...                       | *(unbound)*                                   | Time buckets and rolling windows. See [Time Series](../usage/time-series.md).                                                                               |
| Cohorts...                           | *(unbound)*                                   | Who first showed up when, and how many came back. See [Cohorts](../usage/cohorts.md).                                                                       |
| Funnel...                            | *(unbound)*                                   | How many people get through a series of steps, and where they drop out. See [Funnel](../usage/funnel.md).                                                   |
| Customer segments (RFM)...           | *(unbound)*                                   | Mark every customer for how recently, how often and how much they bought, and name the segment. See [Customer segments (RFM)](../usage/rfm.md).             |
| Batch convert...                     | *(unbound)*                                   | See [Batch Convert](../usage/batch-convert.md).                                                                                                             |
| Schema drift...                      | *(unbound)*                                   | See [Schema Drift](../usage/schema-drift.md).                                                                                                               |
| Merge versions...                    | *(unbound)*                                   | Merge two or more edited versions of a table. See [Merge Versions](../usage/merge-versions.md).                                                             |
| Earlier versions...                  | *(unbound)*                                   | Open, compare or restore a version a save replaced. See [Earlier Versions](../usage/earlier-versions.md).                                                   |
| View cell contents...                | *(unbound)*                                   | Show what the selected binary cell holds. See [Binary cells](../usage/binary-cells.md).                                                                     |
| Open the cell's file                 | *(unbound)*                                   | Open the file the selected cell names in its default app. See [File paths in cells](../usage/table-view.md#file-paths-in-cells).                            |
| Show the cell's file in file manager | *(unbound)*                                   | Show that file in its folder. See [File paths in cells](../usage/table-view.md#file-paths-in-cells).                                                        |
| Open the cell's file in new tab...   | *(unbound)*                                   | Read that file into a new tab. See [File paths in cells](../usage/table-view.md#file-paths-in-cells).                                                       |
| Copy the cell's file path            | *(unbound)*                                   | Copy the full path the selected cell names. See [File paths in cells](../usage/table-view.md#file-paths-in-cells).                                          |
| Export database tables...            | *(unbound)*                                   | Export a schema's tables to files. See [Database Connections](../usage/database-connections.md).                                                            |
| Load into database...                | *(unbound)*                                   | Write the cloud file of the active tab into a database table. See [Cloud Storage](../usage/cloud-storage.md#load-a-file-into-a-database).                   |
| Generate test data...                | *(unbound)*                                   | New rows shaped like the table, to share. See [Test Data](../usage/test-data.md).                                                                           |
| Report...                            | *(unbound)*                                   | HTML profiling report. See [Report](../usage/report.md).                                                                                                    |
| SEPA transfer file...                | *(unbound)*                                   | Write the rows as payments into a SEPA credit transfer file for online banking. See [SEPA transfer file](../usage/sepa-transfer.md).                        |
| Auto-refresh...                      | *(unbound)*                                   | Read a database or API tab again at a fixed interval. Same as **View → Auto-refresh...**.                                                                   |
| Fuzzy join...                        | *(unbound)*                                   | See [Fuzzy Join](../usage/fuzzy-join.md).                                                                                                                   |
| Data drift...                        | *(unbound)*                                   | How one dataset changed between two versions. See [Data Drift](../usage/data-drift.md).                                                                     |
| Relationship map...                  | *(unbound)*                                   | Which tables link to which, and on which columns. See [Relationship Map](../usage/relationship-map.md).                                                     |
| Database overview...                 | *(unbound)*                                   | Every table and column of the databases you tick, read from the catalogue. See [Database overview](../usage/database-overview.md).                          |
| Correlation...                       | *(unbound)*                                   | Pairwise correlation over the numeric columns. See [Correlation](../usage/correlation.md).                                                                  |
| Find lookup tables...                | *(unbound)*                                   | Columns that always follow another column. See [Find Lookup Tables](../usage/lookup-tables.md).                                                             |
| Cell history...                      | *(unbound)*                                   | The commits that changed the selected cell. See [Cell History](../usage/cell-history.md).                                                                   |
| Show rows behind this number         | *(unbound)*                                   | The source rows behind the selected figure of a pivot, summary, cohort, funnel or RFM result. See [Rows behind a number](../usage/rows-behind-a-number.md). |
| Compare distributions...             | *(unbound)*                                   | See [Compare Distributions](../usage/compare-distributions.md).                                                                                             |
| Referential integrity...             | *(unbound)*                                   | Values in one column with no match in another. See [Referential Integrity](../usage/referential-integrity.md).                                              |
| Transpose                            | *(unbound)*                                   | Swap rows and columns into a new tab.                                                                                                                       |
| Compare rows...                      | *(unbound)*                                   | Put the selected or marked rows side by side, field by field.                                                                                               |
| Random sample...                     | *(unbound)*                                   | Open a new tab holding a chosen number of random rows.                                                                                                      |
| Load whole table...                  | *(unbound)*                                   | Count the rows of a partly loaded table and offer to download the rest.                                                                                     |
| Tidy up...                           | *(unbound)*                                   | Whitespace, casing and empty rows or columns in one pass. Refused in read-only mode.                                                                        |
| Date/Time calculation...             | *(unbound)*                                   | Differences between dates, and date arithmetic into a new column.                                                                                           |
| Compare with git version...          | *(unbound)*                                   | Diff the open file against a revision from its git history.                                                                                                 |
| Explain this file                    | *(unbound)*                                   | Ask the assistant what the open table is. Needs a chat profile.                                                                                             |
| Report AI content...                 | *(unbound)*                                   | Report inappropriate assistant output.                                                                                                                      |
| My IP address...                     | *(unbound)*                                   | Show the IPv4 and IPv6 addresses servers see this computer at, for a firewall rule.                                                                         |
| Fix duplicate names...               | *(unbound)*                                   | Rename columns, opened on those that share a name.                                                                                                          |
| Parse in new tab: Cell...            | *(unbound)*                                   | Read the selected cell's text as another format, in a tab of its own.                                                                                       |
| Parse in new tab: Row...             | *(unbound)*                                   | The same for the selected cell's row.                                                                                                                       |
| Parse in new tab: Column...          | *(unbound)*                                   | The same for its column.                                                                                                                                    |
| Parse in new tab: Whole table...     | *(unbound)*                                   | The same for the whole table.                                                                                                                               |
| Check for updates...                 | *(unbound)*                                   | Ask for a newer version. A copy from the Microsoft Store opens Octa's page there.                                                                           |
| Export debug report                  | *(unbound)*                                   | Write a report without personal data for a bug report.                                                                                                      |
| About...                             | *(unbound)*                                   | Version, licence and links.                                                                                                                                 |

All of these are rebindable in **Settings → Shortcuts**, which refuses to let two
actions share the same combination.

An action listed as *(unbound)* ships with no default combination, because every
<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+letter is already taken (and
<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>C</kbd> / <kbd>X</kbd> / <kbd>V</kbd> fire
the clipboard on the table regardless). Assign one yourself if you use it often;
the menu entry works either way.

## Cheat-sheet (most-used)

If you only remember a handful:

|                                               |                   |
|-----------------------------------------------|-------------------|
| <kbd>Ctrl</kbd>+<kbd>O</kbd>                  | Open              |
| <kbd>Ctrl</kbd>+<kbd>S</kbd>                  | Save              |
| <kbd>Ctrl</kbd>+<kbd>F</kbd>                  | Search            |
| <kbd>Ctrl</kbd>+<kbd>Z</kbd> / <kbd>Y</kbd>   | Undo / Redo       |
| <kbd>F4</kbd>                                 | Cycle view        |
| <kbd>F8</kbd>                                 | Read-only         |
| <kbd>Ctrl</kbd>+<kbd>J</kbd>                  | SQL panel         |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>T</kbd> | Reopen closed tab |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>W</kbd> | Fit all columns   |

## See also

- [Settings → Shortcuts](settings.md#shortcuts), the rebinding UI.
- [Table view](../usage/table-view.md) for context on the navigation
  and selection shortcuts.
- [Editing](../usage/editing.md) for context on the editing shortcuts.
