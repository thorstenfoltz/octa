The big one is **Libraries**: give a database, a schema, a table, a folder,
a file or a cloud folder a name once, and every SQL query can use it by that
name, next to your open tabs. Seven more AI providers have an entry of their
own, the assistant now asks before it uses a saved connection, and Octa's
SQL engine is now DuckDB 2.0. There are many fixes too: Ask works on
database tabs and keeps your question, a copy takes only the rows on screen,
codes such as `01067` keep their leading zero, comparing by key puts every
value under the right column, Finder on macOS opens files in Octa, and the
first SQL query no longer downloads anything.

## What's new

### Libraries

A library gives a name to something you query often: a whole database
connection, a catalog, a schema or one table of it, a folder or a file on
this computer, or a folder or object in a cloud connection. Make one under
**Settings > Libraries**, or with **+ New library...** at the bottom of the
SQL panel's workspace list. Switch on the panel's **Libraries** button
beside **Run on**, and a query names it like any table, in joins, UNIONs,
subqueries and CTEs.

- **How a query names it.** A single table or file goes by the library's
  name alone, a schema or a folder as `library.table`, a whole database as
  `library.schema.table`. The form shows how to write it before you save.
  A name one or two letters off a library's says which library it probably
  meant, and a library of several tables named as if it were one says to
  name one of its tables, with an example.
- **Nothing connects until a query uses it.** Starting Octa, reopening the
  last session and opening the SQL panel reach nothing. A library connects
  when a query that uses it runs, when you press **Test connection**, or
  when you open it in the workspace tree to browse its tables. Test
  connection asks the source one quick question, so it answers fast even
  on a bucket with millions of objects.
- **Read live where it can be.** PostgreSQL, Redshift and MySQL
  connections, DuckDB and SQLite files, and Parquet, CSV and JSON files on
  this computer are read in place, so a query always sees what is there
  now. Every other server, cloud objects and formats DuckDB cannot read are
  fetched the first time a query names a table, and only what the query
  needs travels: the columns it uses, its conditions on that table and its
  LIMIT.
- **Counting and grouping run on the server.** A SELECT that counts, sums,
  averages or takes the minimum or maximum of one fetched table, with GROUP
  BY, runs on that table's own server, and only the result comes back.
  Where a server could answer differently, for example when sorting text,
  the table is fetched instead. That is slower, never different.
- **Fetched tables are reused** while their source says it has not
  changed. They are kept as Parquet files in Octa's settings folder or a
  folder of your choice, up to 1 GB by default, and deleted when Octa
  closes unless you switch on **Keep fetched tables when Octa closes**. A
  fetched table holds at most as many rows as the **Initial-load row cap**,
  says so when it was cut, and **Fetch all rows** on the library lifts the
  limit.
- **Folders below the folder.** A folder library chooses what its
  subfolders become: left out, each file a table, each folder a table
  (folder names such as `year=2026` become columns), files of one name one
  table, or the whole folder one table. On this computer, on SFTP and
  WebDAV servers and in S3, Azure and Google Cloud.
- **Delta, Iceberg and Lance tables** inside a folder library read as
  tables, on this computer and in the cloud. A Google Cloud connection can
  hold an HMAC key for its Delta and Iceberg tables.
- **Packed files.** `orders.csv.gz` and other `.gz` and `.zst` files are
  tables like their plain twins, named `orders`.
- **Two libraries, one source.** When a query uses two or more libraries
  that read from one database, cloud connection or folder, Octa asks first,
  since running the query on that source itself is usually faster. The
  question can be switched off.
- **On the command line and over MCP.** `octa --sql` and the MCP tool
  `run_sql` know every library, and a query of libraries alone needs no
  file. `--add-library`, `--remove-library`, `--list-libraries` and
  `--test-library` manage them, and the new MCP tool `list_libraries` lists
  them without connecting to anything. The assistant uses them too.

Libraries replace the SQL panel's **+ Add table...**, **Attach
database...**, **Attach connection** and **Attach cloud**. A library does
what each of them did and stays saved for the next query and the next
editor. Other open tabs are still there by their names.

### Ask remembers and checks

- **Questions** beside the Ask box lists what you asked before, the latest
  first. Picking one puts it back into the box and sends nothing.
- **The next answer replaces the query Ask wrote before**, as long as you
  have not changed it, and Ask sees the question before, so *now only 2024*
  works. **Undo** in the line under the box puts the editor back to how it
  was before the answer.
- **Checked before you see it.** A query on your local tables is checked by
  DuckDB without running it, and a filter in the search bar that names a
  column that does not exist goes back to the assistant. Either way the
  assistant gets one chance to correct itself.
- **Ask sends example values** (off by default) sends up to five different
  values of each column along, so that *Germany* can become `DE`. Without
  it, only column names and types go.

### Seven more AI providers

**xAI (Grok)**, **Mistral**, **DeepSeek**, **OpenRouter**, **Groq**,
**Moonshot AI (Kimi)** and **Z.ai (GLM)** each have an entry of their own
under **Settings > Chat / Assistant**. The address is filled in, so a key is
all it takes, and an EU or other address the vendor offers can be typed
instead.

### The assistant asks before it uses a saved connection

Before the assistant uses a saved database connection, cloud connection or
API endpoint, Octa holds the call and asks you in a window that names the
connection and shows what the assistant wants to do with it. **Allow in
this chat** lets it use that connection until you start a new chat. Each
connection and endpoint has a box **Ask before the Assistant uses this
connection**, on for new and existing ones, to untick where you trust it.
The MCP server and the command line never ask, since whoever runs them has
already picked the connection.

### Copy on code blocks

A code block in an assistant reply has a **Copy** button at its top right,
which copies the code exactly as written. The Markdown preview, the Help and
the book reader have it too.

### File paths in cells

Right-click a cell whose text is the path of a file or folder and the new
**File** menu opens it in the app your system uses, shows it in your file
manager, reads it into a new tab or copies its full path. A bare file name
is looked for next to the file the table came from. Each of the four has a
shortcut, unbound by default.

### Open several tables at once

The table picker that a workbook or database file raises has a tick box on
every table, with **All** and **None**, and **Open ticked tables** opens them
together. A double-click on a name still opens that table alone.

### Change the order of saved lists

Database and cloud connections, API endpoints, libraries and model profiles
in Settings have a `::` handle and arrows in front of each entry. The
sidebars, **Run on** and every picker follow the order. The order never
decides which connection a name or an address finds.

### Test a cloud connection

The cloud connection form in Settings has **Test connection**, as the
database form already had. It asks the service one question, so it answers
in about a second. An SFTP server is always asked with the password you
typed, never through an earlier session.

### SQL engine: DuckDB 2.0

Octa now runs DuckDB 2.0.1. Four things in a query behave differently from
DuckDB 1.x:

- `x -> x + 1` in a function such as `list_transform` is an error. Write
  `lambda x: x + 1`.
- `a // b` and `a % b` where `b` is 0 are an error instead of NULL.
  `TRY(a // b)` gives NULL again.
- `text ~ 'pattern'` matches anywhere in the text. `regexp_full_match`
  asks for the whole text.
- `X'41'` is bytes, not text.

A DuckDB `VARIANT` column, where every value has a type of its own, shows
as text and can only be read, so a save never changes it. DuckDB 2.0 and
the add-ons now built in (see the fixes) make Octa about 28 MB larger
installed.

### Smaller things

- **SQL autocomplete** finds names that contain what you typed, not only
  names that start with it: `se` finds `session`, `house` and `user_id`.
  Names that start with it still come first.
- **Settings has a Save button** beside **Apply**, which saves and keeps
  the window open.
- **Check a download.** Release files are now signed with a record of the
  workflow that built them, and `gh attestation verify` proves a file came
  from Octa's own release on GitHub. The installation guide shows how.
- The Docker image is built on Debian 13.

### New settings

- **Settings > Libraries**, the list of libraries.
- Under **Settings > SQL > Libraries**: **Ask when libraries read from one
  source** (on), **Keep a fetched table for minutes** for sources that
  cannot tell whether they changed (0, fetch again every query), **Keep
  fetched tables when Octa closes** (off), **Size limit for fetched
  tables** (1 GB, or Unlimited), **Objects listed in a cloud folder at
  most** (100,000, or Unlimited) and **Folder for fetched tables**.
- **Ask sends example values** (off) and **Questions Ask remembers** (50)
  under **Settings > Chat / Assistant > Global options**.
- **Ask before the Assistant uses this connection** on every database
  connection, cloud connection and API endpoint (on).
- **HMAC access ID** and **HMAC secret** on a Google Cloud connection,
  for Delta and Iceberg tables in a library. On the command line,
  `--hmac-env` with `--add-connection`.
- **Copy hidden columns** under **Settings > Table View > Cells** (on).

## Fixes

### Ask

- **Ask on a database tab did nothing.** With a table of a database chosen,
  Ask read the table's foreign keys on the busy connection, and every later
  question was dropped without a word. Ask answers there now.
- **Your question vanished** once the answer came, and switching the search
  bar's Ask off and on lost it too. It stays now, to change and ask again,
  until you clear it with the **x**.
- **A slow answer could not be stopped, and an error showed only briefly**
  in the status bar. A line under the box now shows who is asked and for
  how long, with **Cancel**, and keeps an error there to read and copy.
- **A longer query, such as one of several `UNION ALL` parts, came back
  from Ask unreadable**, because its line breaks broke the reply apart.
  Ask takes the query as a code block now.
- **A reply starting with WITH could carry a write into the editor**, such
  as a CTE that deletes, while a query starting with VALUES or DuckDB's
  FROM was refused. Ask now takes any one statement that only reads and
  refuses one that writes anywhere.

### Assistant and privacy

- **The first SQL query and the first DuckDB file downloaded a DuckDB
  add-on**, although Octa is offline by default. DuckDB's `icu`, `json` and
  `parquet` add-ons are built in now, so nothing is downloaded.
- **The SQL the assistant and the MCP server run could use credentials**
  stored with DuckDB's own `CREATE PERSISTENT SECRET`. They are kept out
  now, and so are Octa's own reads of Delta, Iceberg and Lance tables. Your
  own SQL in the SQL panel and with `octa --sql` can still use them.
- **The Codex subscription program could use its own shell, apps and
  browser** while answering. They are switched off now, and it runs
  read-only.

### Copying and pasting

- **A copy took rows the filter hid.** A selected column copied every row,
  a block of cells copied blank lines for the hidden rows between, and
  **Cut** emptied them too. Every copy and **Copy as** format now takes the
  rows on screen, and Ctrl+X empties exactly what it copied, undone with one
  Ctrl+Z. Hidden columns still come along, as in a spreadsheet, unless you
  switch off the new **Copy hidden columns**.
- **A cell with a line break pasted back as several rows.** It is copied in
  quotes now, as spreadsheets do, so it pastes back as one cell. The SQL
  results and the compare view copy the same way.

### Data

- **Codes with a leading zero lost it.** A postcode such as `01067` or a
  part number `0007` was read as a number, so a save or a conversion wrote
  `1067`. Such a column stays text now. A lone `0` and `0.5` are still
  numbers.
- **Comparing by key put values under the wrong columns** when the second
  table had its columns in another order. The keyed comparison in the
  Compare view, `octa --diff --diff-mode join`, the MCP tool `diff_tables`
  and the database comparison now match columns by name.
- **Open duplicates in a new tab showed values from before your edits.** It
  shows the table as it is now.
- **In an exported chart, the category labels did not line up** with the
  bars and points they belong to. They do now, in PNG, SVG and PDF.
- **Excel workbooks were read twice**, once for the values and once for
  the formulas. One pass does both now, about three times faster with
  several sheets.

### Connections

- **Of two cloud connections covering the same address, the one saved
  first was used**, so an account-level connection could win over the one
  you made for that bucket. The most specific one wins now: a bucket over
  an account, a longer path prefix over a shorter one. Two equally
  specific ones are refused with both named.
- **Two connections could share a name**, and the command line and the
  assistant then took whichever came first. Names of database and cloud
  connections and API endpoints are unique now, ignoring capitals, and a
  name two older entries share is refused with both listed.
- **A database tab with a hash or calculated column kept asking about write
  conflicts**, because every answer in that dialog was skipped.
- **Saving back over SFTP left a moment without the file**, since the old
  file was removed before the new one took its name. On a server that
  offers it, as OpenSSH does, the swap is one step now. The MCP tools keep
  the user name in SFTP addresses and no longer report a copy on one SFTP
  server as done by the server.

### Windows and macOS

- **On Windows, a sign-in page could open cut off** at the first `&` of its
  address, Snowflake's included. Octa opens addresses and files through
  Windows itself now.
- **Finder on macOS could not open files in Octa.** Right-click a data file
  and choose **Open With > Octa** now. Finder lists Octa for the formats it
  reads without making it the default app, and **Change All...** in a
  file's info window makes it one. A file dropped on Octa's Dock icon opens
  too, in the Octa already open or a new one.

### Smaller fixes

- **Reset to defaults in Settings dropped your API endpoints** and their
  keys. It keeps them now, and your libraries too.
- **Testing a model profile said "Connection OK OK".**
- **`octa --mcp` with `--mcp-tools` or `--mcp-without`** counted the
  assistant's own tools among the hidden ones in its start-up line.

### Documentation

- **The pages of about 20 MCP tools left out `open_tab`**, and those of
  `list_objects` and `partition_table` left out `recursive` and `layout`.
  They list every parameter now.
- **The tool counts and token figures** in the MCP and assistant pages were
  out of date, and five settings had no TOML key on the settings page.
  Both are corrected.
