This release is mostly fixes. Many of them stop a save, a convert or a
change of type from altering values without a word, so it is worth updating
from 0.23.0. It also adds a **Graph view** for JSON and YAML, lets **Classify
with Jev** ask a server of your own, and opens every dataset of an HDF5 file.

Some fixes matter for files you already have. Octa lost part of some values
when it read, saved or converted them: Parquet and Arrow times finer than a
millisecond, binary cells in JSON, YAML and TOML, ORC decimals between -1 and
0, and dBASE `F` fields. The first entries under **Fixes** say which files to
convert again.

If you connect to Elasticsearch, OpenSearch or ClickHouse without TLS, read
**What behaves differently** first: such a connection needs `http://` in
front of its host now.

## What's new

### Graph view for JSON and YAML

**View > Graph** draws a JSON or YAML file as boxes joined by lines. Every
object and list is a box and a line runs to the box it holds, so you see
what belongs to what.

- **Move around** by dragging empty space, zoom with the wheel, or press
  **Zoom to area** and drag a rectangle. **Fit to window** shows everything
  that is open.
- **Move boxes** by dragging them. The boxes a box opens move along, and
  <kbd>Shift</kbd> moves it alone. **Reset layout** puts them back.
- **Show only this branch** and **Hide this branch** on a box's right-click
  menu take the rest out of the picture.
- **Edit** a value or key with a double-click, as in the tree.
- **Export PDF, PNG or SVG** saves what the graph shows, also what lies
  outside the window.

It works for `.json`, `.jsonl`, `.yaml`, `.yml` and `.ipynb`. A box shows 50
entries at first, which **Settings > Performance > Graph view: entries per
box** changes.

### Classify with Jev on a server of your own

Models that answer like Jev, such as Kev, Laya and Von, can run on your own
computer or network. Type the address into **Settings > Classify with Jev >
Own server (Kev, Laya, Von)**, and the cells go there and nothing goes to
TypeSafe AI.

- The two keys never mix. Your TypeSafe key is never sent to your own server,
  and the other way round.
- A wrong address stops the run. Nothing falls back to TypeSafe AI.
- On the command line, set `OCTA_JEV_SERVER`, `OCTA_JEV_MODEL` and, if the
  server asks for one, `OCTA_JEV_SERVER_KEY`. There is no flag and no MCP
  parameter for the address, so an AI agent cannot choose where your data
  goes. The answer of `classify_rows` names the server it asked.

### Smaller additions

- **Every dataset of an HDF5 file** is listed in the table picker, named by
  its path (`/sensors/temperature`). Before, only the first one opened. The
  command line's `--table` and the MCP tools take the same path.
- **Settings > SQL > Time zones** decides whether SQL and **Join tables**
  compare two time zones by the moment or by the clock you see. 09:00 in
  Berlin and 07:00 in UTC are the same moment on a summer day. By default SQL
  compares the clocks and **Join tables** the moments.
- **`--head`, `--tail`, `--sample` and `--schema` read `--table`**, so they
  show one sheet of a workbook, one table of a database file or one dataset
  of an HDF5 file. Before, they ignored it and showed the first.
- **The MCP tool `edit_table` takes `output_path`** and writes the edited
  table there, leaving the source as it was.

## What behaves differently

- **Elasticsearch, OpenSearch and ClickHouse use HTTPS** when the host has no
  `http://` or `https://` in front, on every port. A password or API key is
  never sent over plain `http://` to another computer: a server on this
  computer and one reached through a jump host are fine. For a network you
  trust, tick **Send the password over plain HTTP** in the connection
  (`password_over_http=true` on the command line). A saved connection to a
  server without TLS needs `http://` in front of its host now, and the error
  says what to write. ClickHouse's default port is 8443, its HTTPS port.
- **A save asks before it leaves cells empty.** A column of a Parquet, Arrow
  or ORC file has one type, so a value of another kind, such as `n/a` in a
  column of whole numbers, has no place there. Octa used to leave such cells
  empty without a word, and cut `2.5` to 2. Now a save lists them and asks.
  The command line prints a `warning:` and the MCP tools return
  `cells_left_empty`.
- **Text stays text when the file says so.** A text column of a Parquet,
  Arrow, ORC, Avro, SQLite or DuckDB file, and a text cell of an Excel or ODS
  workbook, opens as text, as Excel and LibreOffice keep it. A version `1.10`
  no longer becomes 1.1. **Change type** turns such a column into numbers or
  dates.
- **A CSV column of text keeps every value as the file writes it.** `TRUE`,
  `1.50` and `1e3` in a column that also holds words stay as they are, so a
  CSV saved again is the same, byte for byte. Numbers in such a column sort
  as text.
- **`10` and `10.0` are the same number** wherever both columns hold numbers:
  in **Compare**, **Merge versions**, the SQL panel's marks of changed cells,
  `--sync-sql`, the **Join key finder**, the check of references and the
  **Relationship map**.
- **A number never drops a leading zero.** Changing a column that holds
  `01067` or `0171 123 456` to **Whole number** or **Decimal number** is an
  error now, and the column stays text. Before, `01067` became 1067. Other
  ticked columns still convert. A recipe's change of type and the MCP tool
  `transform_columns` refuse too. To drop padding zeros on purpose, cast the
  column in the SQL panel.
- **`transform_columns` refuses a change of type that would leave a value
  behind.** The MCP tool names the column, how many values do not convert and
  the first of them, and writes nothing. **Change type** in the app still keeps
  such values as text, where you see them.
- **A rename onto a name another column has is refused**, in the column
  header, in a recipe and in `transform_columns`. Before, the table ended up
  with two columns of one name.
- **Anonymise names a combined hash after its columns** (`hash_id_joined`),
  not their positions (`hash_0_4`). A chosen name another column has is
  refused.
- **The command line refuses `--table`** on an action that does not read it,
  instead of ignoring it.
- **A text stays a text when edited in the JSON or YAML tree.** A postcode
  `"01234"` corrected to `01235` keeps its leading zero. Before, it became the
  number 1235. A number, `true`, `false` or `null` still takes the type of
  what you type.
- **ODS, Avro and ORC files store real dates.** Dates and dates with times
  were written as text, so other programs did not see them as dates. A column
  that still holds a value that is not a date stays text. An Avro `timestamp`
  written by another program opens on the UTC clock.
- **CSV times that show their offset** (`2020-07-01T09:35:48+02:00`) are
  saved as dates in that time zone when every value has the same offset. When
  the offsets differ, they are written as text, as they were in the file.
  **Change type** turns them into dates in UTC if you want that instead.
- **An empty cell in TOML** leaves its key out of that row. Before, it was
  written as an empty text, and a number column with gaps came back as text.

## Fixes

### Lost or changed data

- **Times finer than a millisecond were cut** when a Parquet or Arrow file was
  read, so a save or convert kept only `.123`. Microseconds and nanoseconds
  are kept now. If you saved or converted such a file with 0.23.0 or earlier,
  do it again from the original.
- **Binary cells in JSON, JSON Lines, YAML and TOML** were written as
  `<3 bytes>`, and a Stata file emptied a binary cell that held a zero byte.
  They are written as the hex the table shows (`00 ff 0a`).
- **ORC decimals between -1 and 0 lost their minus sign** when read, so
  `-0.01` became `0.01`, and the column opened as text. If you converted such
  a file, do it again.
- **dBASE `F` fields lost digits**: `1234567.891` read as `1234567.875`.
  Shapefile attributes had the same fault.
- **A save rounded a decimal column to its places** and said it had saved:
  `2.5` typed into a column of whole decimals became 3. The column now grows
  to hold the digits, and **Undo** puts the old type back with the value.
- **Rows longer than the CSV header lost their extra values.** They go into
  added columns now, as in Excel, and a note says how many rows had them.
- **An empty cell became 0, 1970 or nothing** when saved to dBASE, Avro,
  SPSS, Stata, ODS or Excel. It stays empty.
- **Moving a file in S3 could delete it.** When S3 refused a copy behind a
  "200 OK", Octa counted the copy as done and the move deleted the original.
- **CSV times with an offset were saved wrong** in other formats. Excel lost
  the seconds, dBASE wrote 1970, SPSS wrote nothing and a DuckDB connection
  got the clock without its offset. Every value is saved as the right moment
  now.
- **Text turned into 0 or false.** A value that could not become a number,
  such as `n/a` in a row added by **Follow file**, came in as 0, or as false
  in a true/false column. It stays as written now.
- **Leading zeros were lost** in four more places: **Fill missing** with a
  fixed value (`00000` became 0), the outputs of a **Conditional column**
  (`007` became 7), min, max and mode in **Summary**, and a column added by
  the MCP tool `edit_table`.
- **The CSV separator was guessed wrong** for a list of one column with a few
  `|` in it, and for a `;` file whose header held a comma.
- **Stata dates opened as plain numbers** such as 23435, and Octa wrote dates
  to Stata as text. Both are dates now.
- **YAML written by Octa** left `NO`, `yes`, `12:30` and `1_000` unquoted, so
  programs that read YAML 1.1, such as PyYAML and Ansible, took Norway's `NO`
  as false and `12:30` as 750. Such texts are quoted now.
- **ODS true and false** were written so that pandas read every true as false.
- **Nanosecond times**, which pandas writes by default, were text in SQL, so
  every date function refused them. DuckDB files and Parquet saves keep them
  to the nanosecond now.
- **Bytes in some Parquet and Arrow layouts** (fixed size, view, dictionary)
  were saved as text. They stay bytes now.
- **32-bit floats** showed, and were saved, as `0.10000000149011612`. They are
  `0.1` now.
- **Very small and very large JSON numbers** were read a little off:
  `1.5e-300` came in as `1.4999999999999998e-300`.
- **A one-column table saved as Markdown** lost its column name.
- **XML values lost their spaces** at the start and end. They are kept now.
- **A line break in a fixed-width value** started a new line and moved every
  line after it. It is written as a space now.
- **TOML columns came back sorted by name.** They keep the file's order now.
- **A key missing from the first record** moved its column to the end when a
  JSON, JSON Lines, YAML or TOML file was read. It stays beside its neighbour
  now.
- **An Excel time just before midnight** (`23:59:59.9995`) read as
  `24:00:00`.

### Saving

- **A failed save could lose the file.** Most formats wrote straight into the
  old file, so a refused value or a full disk left neither the old file nor
  the new one. Every save now writes a new file first and replaces the old
  one only when it is complete.
- **A column name a format cannot hold** is refused by name, two columns of
  one name included. Before, it was changed or cut.
- **A save that never reached the file** (a failed auto-save, a `.gz` that
  could not be packed again, a failed cloud upload or Save As) left the tab
  marked as saved. It stays unsaved now.
- **SQLite and DuckDB files** get only the cells you changed, in the row they
  came from, also in `WITHOUT ROWID` tables and after a changed key. A row
  that another program removed meanwhile stops the save instead of reporting
  success. A DuckDB column named `rowid` opens as itself.
- **A semicolon CSV written back** by `--merge-out`, `--recipe-out`, an MCP
  tool or a settled Git conflict got commas and points. It keeps its
  separator, decimal mark, character set and byte order mark now.
- **Merge versions** gave a column the type of the first version, so `2.5` in
  a later one landed in a column of whole numbers.
- **Undo and redo** after inserting or removing rows or columns could put
  edits and marks on the wrong cells.
- **Rows loading in the background** no longer drop the first rows of a tab
  that has unsaved changes.

### Cloud storage

- **Closing waits for an upload.** Closing a tab or quitting Octa while a save
  is still uploading waits until it has arrived. When that takes more than a
  moment, a window offers **Close without waiting**. A failed upload leaves
  the tab unsaved and asks.
- **Two quick saves of one file** could arrive in the wrong order, the older
  last. Uploads to one file take turns now, and **Refresh** waits for a
  running upload instead of reading the old file.
- **A Hugging Face listing could send your token to another host**, through a
  next page elsewhere, or name a file outside the dataset. Both are refused.

### Excel

- **Renaming a column of an Excel table** (**Insert > Table** in Excel) and
  saving into the workbook changed only the header cell, and Excel repaired
  the file on opening. Now the table's column and every formula that uses it,
  such as `SUM(Sales[price])`, get the new name too. An empty name, a name the
  table already has or one longer than 255 characters asks first.

### Dates and time zones

- **Two time zones** were compared by the clock in **Compare**, **Join
  tables**, **Merge versions**, **Union** and the date calculations, so 09:00
  in Berlin and 07:00 in UTC on a summer day did not match. They are compared
  by the moment now.
- **The hour that comes twice** in autumn, when the clocks go back, shows its
  offset (`02:30:00+02:00`, then `02:30:00+01:00`), so the two are told apart
  and sort in order.
- **A monthly forecast** from month ends drifted to the 29th after
  February.

### SQL

- **Every column of a SQL result was text**, so a result saved as Parquet
  held its numbers and dates as text. Results keep their types now, unsigned
  and very large whole numbers included.
- **Times with an offset lost it in SQL.** `09:35+02:00` and `09:35-05:00`
  sorted and compared as the same time. Each is its moment on the UTC clock
  now, or on the column's own clock when the column names a time zone.
- **A table with two columns of one name** (capitals aside, `Name` and
  `name`) was refused. The later column is called `name_2` in SQL now, and a
  note says so.
- **An attached SQLite file left out a table it could not read** without a
  word. `--sql` names it in a warning, and `run_sql` lists it.
- **Format SQL could change what a query means.** Strings, numbers and
  columns named like keywords (`status`, `month`) stay as typed now, and in
  one-line mode a `-- note` becomes `/* note */` instead of swallowing the
  rest of the query.
- **SQL dumps**: MySQL binary values and Postgres `bytea` arrive as bytes,
  MySQL `BIT` stays a number, and comments and commas inside text that runs
  over several lines are kept. A MySQL dump that stopped the reader or lost
  tables opens whole.
- **`--sync-sql`** wrote columns the server table does not have, so the server
  refused the whole script. It writes the shared columns only now, and no
  longer misses a change such as `0007` to `7`.

### Analysis

- **Quartiles in Summary and `profile`** are exact now, and **Outliers** by
  the quartile rule flag the same rows pandas does.
- **Fill missing** works out **Mean** and **Median** on the digits (the mean
  of 10.10, 0.20, 5 and 7.5 was 5.699999999999999). A fixed value in a text
  column stays text, and decimals in a column of whole numbers are kept.
- **Pivot rows** came back in a new order on every run. They are sorted now.
- **Rank** in a calculated column gave ids of 19 digits that differ only at
  the end one rank.
- **Number bands** had edges such as `21.179999999999993`.
- **Harmonise** and **Schema drift** stumbled over decimal columns of
  different widths.
- **Schema export** wrote code that did not run for a column named `order`,
  `group`, `user` or `from`, or `type` in Rust. Such names are quoted or get
  a safe name with an alias.

### JSON and YAML tree

- **The tree could be edited in read-only mode.** It still unfolds and copies,
  but values and keys cannot be typed and the `+` button is greyed.
- **A key with a dot in its name** (`{"a.b": 1}`) shared its place with
  `{"a": {"b": 1}}`, so editing the one changed the other.
- **A YAML tree edit dropped quotes elsewhere in the file**: `'NO'` came
  back bare, which YAML 1.1 reads as false. Every text keeps its quotes, or
  lack of them, as the file had it. Comments, anchors and tags are still lost
  on a tree edit.

### Smaller fixes

- **A chart of a table with no rows** said "No rows match the current
  filter". It says the table has no rows now, and so do `--forecast`,
  `--seasonality` and the MCP tools.
- **Seasonality** spoke of a forecast when a series was too short or its
  steps uneven.
- **The MCP tool `transform_columns`** wrote `1.0` for the number 1 cast to
  text.
