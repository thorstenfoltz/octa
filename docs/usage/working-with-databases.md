# Working with Databases

What you can do once a connection is set up (see
[Database Connections](database-connections.md)): browse the server, open
tables, run SQL on the server or locally, edit and write back, copy tables
between servers and export them to files. The same actions from a script are on
[Databases from the CLI](../cli/databases.md).

## Browsing

![Databases sidebar tree](../assets/screenshots/db-sidebar-tree.png)

**File > Databases** toggles a sidebar tree of your connections.
Expand a connection to list its schemas, expand a schema to list its
tables, and click a table to open its first rows in a tab. A schema lists
every one of its tables, also on servers that hand the list out a page at a
time (Athena sends 50 at once, Cosmos DB and BigQuery page theirs too).

Views are listed with the tables and carry a dimmed **view** after their
name (materialised views too). A plain name is a table. A view opens like
a table, and the server builds its rows from the view's query when you
open it. Every engine that has views lists them, SQL Server, Snowflake and
Exasol included, and MongoDB and Cassandra mark their views the same way. So
does the [table picker](tabs-and-sidebar.md#multi-table-databases-table-picker)
for a database file.

The search box under the header narrows the tree to matching names as you
type, and **Search all** (or <kbd>Enter</kbd>) looks through every schema of
the expanded connections, including the ones you have not opened. See
[Sidebar Search](sidebar-search.md). To read an open table again, right-click
its tab and choose **Refresh** (see [Refresh a Tab](refresh-tab.md)).

A table opens **one page at a time**: Octa reads
[**Settings > Performance > Live database page size**](../reference/settings.md#performance)
rows (100,000 by default), and fetches the next page in the background
as you scroll towards the bottom, exactly as a large Parquet file does.
The status bar shows the count it has so far with a `+`, and says
"Loaded all N rows" once the table runs out. Lower the page size if
opening a table feels slow.

This is a separate setting from the initial-load row cap, which sizes a
local file read. The same number of rows over a database connection is
megabytes of JSON crossing the network, and Databricks refuses any
single result larger than 25 MiB. The CLI and the MCP server cannot
scroll, so they ignore the page size and use the initial-load cap.

**Hide a connection** you rarely open: right-click it and choose **Hide**.
It leaves the tree, and a greyed **Hidden (n)** line at the bottom counts
what is hidden. Click that line to see them, then **Show** beside one (or
**Show** on its right-click menu) puts it back. Hiding only tidies the tree:
the connection stays in Settings, in **Run on** and every other picker, in the
command line and the MCP server, and libraries built on it keep working.
**Search all** leaves hidden connections out. The Cloud sidebar and the SQL
panel's list of libraries hide the same way.

**Right-click a table** for **Copy to another connection...** and
**Show metadata...**. "Show metadata" opens a read-only tab with the
table's columns; on Databricks it runs `DESCRIBE TABLE EXTENDED`, so the
tab also carries the detailed table information (location, format, owner,
properties). Other engines return their column schema
(`information_schema.columns` or the engine's `DESCRIBE`).

Trino, Snowflake, Databricks and BigQuery have a three-level namespace, so
their tree has an extra top level: **catalog > schema > table** (a
Snowflake database, a Databricks catalog, or a BigQuery project). Each
level loads when you expand it. Browsing every BigQuery project needs
the `resourcemanager.projects.list` permission; the connection's token
uses the cloud-platform scope, which covers it. A public project such as
`bigquery-public-data` is in nobody's project list: keep your own project in
the connection's Database field and name the public one under **Also show
projects** (see [Google BigQuery](database-connections.md#google-bigquery)),
and the tree lists it too. The other engines stay
two-level: MySQL/MariaDB, ClickHouse and Exasol are genuinely
two-level, a PostgreSQL / Redshift / CockroachDB / YugabyteDB / SQL Server /
Oracle / SAP HANA connection browses the one database it is connected to (for
Oracle, the schemas of the service it connected to, minus the ones Oracle
ships), MongoDB lists databases and their collections, Cassandra
keyspaces and their tables, Cosmos DB databases and their containers, and
Firestore the project's databases and their collections. Elasticsearch,
OpenSearch and DynamoDB keep everything under one schema, `main`.

Octa keeps one live connection per saved connection and reuses it
across sidebar listings, table opens, and server queries (a dead
connection reconnects automatically), so browsing several servers side
by side stays snappy. Editing a connection in Settings drops its cached
connection.

A database tab is **read-only** unless its connection has **Allow
writes** on *and* Octa can discover a row key for the table (a primary
key, or a NOT NULL unique constraint) - see
[Editing and write-back](#editing-and-write-back). Read-only tabs show
the usual `[Read-only]` pill, which stays for as long as the tab is
open, and a status message explaining why, which fades after the time
set in **Settings > Appearance** like every other message.
**ClickHouse** and **BigQuery** tables have no discoverable primary key,
so their tabs always open read-only; query and copy them, and write with
**Run on** the server or **Write result to DB...**.

## Editing and write-back

When a connection has **Allow writes** on and the opened table has a
primary key, its tab opens fully editable: edit cells, insert and
delete rows, add columns - the same tools as any file tab, undo
included. Nothing reaches the server until you save.

**Ctrl+S** (Save) diffs your edits against the loaded baseline and
shows a confirmation dialog listing exactly what would change on the
server: how many updates, inserts, and deletes, plus any added columns,
and the target `schema.table @ connection`. Confirm and Octa applies
the whole diff in **one transaction**, keyed by the primary key
(`ALTER TABLE ADD` for new columns, `DELETE` / full-row `UPDATE` /
`INSERT` per row). If anything fails the transaction rolls back and
your edits stay in the tab, so you can fix the problem and save again.

The confirmation dialog is on by default. Turn it off under **Settings >
Databases > Confirm database write-back** if you write back constantly and
the prompt is in the way; Save then applies the diff immediately. Both paths
use a single transaction and both roll back on failure, so the setting
changes whether you are asked, not how safely the write happens.

Things to know:

- **No row key, no editing.** Saving builds an `UPDATE ... WHERE key =`
  per changed row, so Octa needs something that addresses exactly one
  server row. A **primary key** is used when there is one. Failing that,
  a **UNIQUE constraint whose columns are all NOT NULL** is taken
  instead - that is the same one-row guarantee, enforced by the server,
  and plenty of tables have one without ever declaring a primary key.
  The narrowest such constraint wins, so the choice is the same at save
  as it was at load. A *nullable* unique column is not enough:
  `WHERE col = NULL` matches nothing, so the save would quietly touch no
  rows.
- **No key at all? Rows are matched on all their values.** On Postgres,
  MySQL, SQL Server, Oracle, Redshift, CockroachDB, YugabyteDB, SAP HANA and
  Exasol, a table with neither a primary
  key nor a usable unique constraint is still editable: the save builds
  `WHERE col1 = old1 AND col2 = old2 AND ...` from the whole baseline
  row, with `IS NULL` where the original value was NULL. A message says
  this is what is happening when the tab opens, and fades like any other
  status message.

    What makes that safe is that **every such statement is checked to
    have touched exactly one row**, inside the transaction. Two rows
    matched (the table holds duplicates the values cannot tell apart) or
    none matched (someone changed the row on the server since you loaded
    it) both abort the whole save and roll back. It refuses rather than
    guesses, so it cannot quietly rewrite the wrong rows - but it does
    mean a table with genuinely identical rows cannot be edited this way.

    ClickHouse and the three catalog warehouses are excluded: their DML
    is not a plain single-row `UPDATE`, so they stay read-only without a
    key.
- **Only the loaded rows are compared.** The tab holds the initial-load
  window; rows beyond it are never touched by a save. Inserts always
  append.
- **Someone else's changes are not overwritten.** See
  [When someone else changed the table](#when-someone-else-changed-the-table).
- **Local SQL mutations lose row identity.** Running a local DuckDB
  mutation on the tab rewrites the snapshot; a later save refuses with
  a "row identity lost" message. Reload the table, or use **Run on**
  the server for mutations.
- **Save as detaches.** Saving the tab to a file exports it and turns
  it into an ordinary file tab; it no longer writes back to the
  server.

### When someone else changed the table

Between opening a table and saving it, a colleague or a scheduled job may
have changed the same rows. Octa does not simply overwrite their work. When
you save, it first reads every row you changed or deleted again, inside the
same transaction, and compares three versions of each: the row as it was when
you opened the table, as it is on the server now, and as it is in your tab.

- Their change and yours in **different cells** of one row are both kept.
  The save writes the combined row, the tab shows their values afterwards,
  and the status line says how many rows also took someone else's changes.
- A row they deleted that you never edited (it only joined the save because
  you added a column) simply leaves your tab.
- The **same cell** changed to different values, a row **you edited but they
  deleted**, or a row **you deleted but they changed** stops the save. Nothing
  is written. A dialog lists each of these rows with the value from when you
  opened the table, the value on the server now, and yours, and asks what to
  keep:

| Situation                    | Your side                  | Their side  |
|------------------------------|----------------------------|-------------|
| Both changed the same cells  | Keep mine                  | Take theirs |
| They deleted the row         | Add it back with my values | Let it go   |
| You deleted, they changed it | Delete anyway              | Keep theirs |

**All mine** and **All theirs** set every row at once. **Save with these
choices** applies them and saves straight away; Octa checks the server once
more, so a change made in the meantime is caught too. **Cancel** closes the
dialog and keeps your edits in the tab, unsaved. Applying the choices clears
the tab's undo history, because the rows now start from the server's version.

Postgres, CockroachDB, YugabyteDB, MySQL, Oracle, SAP HANA and SQL Server
lock the rows they read again until the save commits, so nobody can change
them between the check and the write. Redshift and Exasol read without a
lock, which leaves a gap of milliseconds. MySQL, MariaDB, Oracle, CockroachDB
and SAP HANA commit an `ALTER TABLE` on their own, and YugabyteDB ends the
transaction at one, so Octa checks the rows again after it: when a save
adds a column and the conflict only turns up after the column was added, the
column stays on the server and the dialog says so.

A table without a key is not merged: its save matches each row on all of its
values and refuses when one of them has changed on the server, as before.

### Exporting the changes as SQL instead

Some teams cannot let a tool write to production directly: the change
has to be reviewed as a script first. **File > Save SQL...** writes
exactly the statements a save would run to a `.sql` file and sends
nothing to the server. The tab stays modified, so you can still save
normally afterwards.

The script is the same one Confirm would execute, produced by the same
code, so a reviewed script and an applied write-back cannot drift
apart. It is wrapped in a transaction and ordered the way the save
applies it: added columns, deletes, updates, inserts.

Save SQL has no keyboard shortcut by default. Assign one under
**Settings > Shortcuts** if you use it often.

### Generating the change as SQL instead of applying it

The command line can also produce that script without the GUI: it compares
a file with a server table and prints the SQL that would make the table match.
See [`--sync-sql`](../cli/databases.md#generating-the-sync-sql).

## Copying a table between servers

![Copy table between servers dialog](../assets/screenshots/db-copy-dialog.png){ .screenshot-placeholder }

Right-click a table in the sidebar tree and pick **Copy to another
connection...** to copy it into a different server (for example MySQL
to Snowflake). Pick the target connection, schema, and table name, and
a mode: **Create new** (error if the table exists), **Append**,
**Replace** (drop and recreate), or
[**Update matching rows**](#updating-matching-rows). Copy works **between any two of the
twenty-two engines**, in either direction; the dialog annotates which lane a
given pair uses.

There are two lanes, chosen automatically:

- **Fast lane** - when *both* engines are DuckDB-attachable
  (PostgreSQL, MySQL/MariaDB, Redshift, YugabyteDB). DuckDB attaches the source
  read-only and the target writable and runs one
  `INSERT INTO ... SELECT`. The data never passes through Octa's table
  model, so there is no row cap and no memory blow-up, and writes to
  PostgreSQL use the binary COPY protocol - far faster than row-by-row
  INSERTs. The DuckDB `postgres` / `mysql` extensions install over the
  network on first use (then cached).
- **Universal lane** - any other pair (a warehouse, ClickHouse, Exasol,
  Oracle, SQL Server, CockroachDB, SAP HANA, or a document store such as
  MongoDB, Cassandra, Elasticsearch, DynamoDB, Cosmos DB or Firestore on
  either side). Octa runs the source query once and writes its rows to the
  target in batches of 50,000 as they arrive, so a warehouse (BigQuery,
  Athena, Snowflake, Databricks) bills one query, not one per batch. DuckDB
  and SQLite files are still read a batch at a time, a query each.
  It is slower because the data passes through Octa, but it works
  for every engine combination, and **Update matching rows** always takes it.
  A Cassandra target takes **Append** and **Update matching rows**, into a
  table that exists (Create new and Replace are greyed with the reason), a MongoDB or Firestore target is a collection, an Elasticsearch
  or OpenSearch target an index, and a Cosmos DB target a container.

**Append** matches the columns by name on both lanes, not by their order, and
capitals do not matter. A source column the target does not have is refused.

A copy of a table onto itself is refused on both lanes, also when source and
target are two connections to the same database.

An empty table can be copied too: **Create new** and **Replace** make the
target table with its columns and no rows. An empty collection or index of a
document store has no columns, so there the copy says so instead.

### Before it starts, and while it runs

Before a copy starts, Octa asks the source how many rows the table has and looks
whether the target table exists. It starts at once when there is nothing to
warn about. Otherwise the window shows what it found and waits for **Start
now**. That happens when:

- the table has more rows than **Ask before database copies over (rows)**
  ([Settings > Performance](../reference/settings.md#performance), 10,000,000 by
  default)
- the server does not say how many rows there are. Octa takes the number from
  the server's own statistics and never counts a table on a server, since that
  reads all of it and may cost money. DuckDB and SQLite files are counted.
- **Replace** would delete a table that exists

The summary also says when the source's provider charges for reading.

The window names the setting and its current number below the summary. The limit
stops no copy, it only decides when the summary comes first. `0` shows it every
time.

While it runs, the window shows the time and, on the universal lane, the rows
written so far. The fast lane hands everything to one statement and reports no
rows on the way. **Stop** ends the copy and says what is in the target. On the
universal lane the batches already written stay. On the fast lane the rows are
taken back, so a new table is there but empty. A stopped **Replace** has
already deleted the old table, and the message says so. A stopped copy cannot
go on where it stopped: use **Replace** to start over, or **Update matching
rows**. Closing the window or quitting Octa stops the copy in the same way.
All three ask first once it has run for more than a minute. To keep it running
out of the way, minimise the window.

Either way, the target connection needs **Allow writes**. Agents can do
the same via the `copy_db_table` MCP / Assistant tool.

## Exporting tables to files

Right-click a **schema** in the sidebar tree and pick **Export tables...** to
write its tables into a folder, one file per table, named after the table. A
**table**'s right-click menu has **Export to file...**, which opens the same
dialog with just that table ticked.

In the dialog:

- **Tables**: every table of the schema, all ticked to start with. **All** and
  **None** tick or untick them, and the find field narrows a long list.
- **Where**: **This computer**, or one of your saved cloud or SFTP
  connections that has **Allow writes** on (the others are greyed with the
  reason).
- **Folder**: on this computer, the folder the files go into, created if it
  does not exist. In a cloud connection, the folder inside it, typed as the
  cloud tree spells it (empty is its top folder); the full address is shown
  under the field.
- **Format**: Parquet (small, and it keeps the column types), CSV, TSV or JSON
  Lines. CSV takes its separator, quoting, decimal mark and character set
  from **Settings > Saving files > Write options**.
- **Replace files that are already there**: off by default, so a table whose
  file is already in the folder is skipped rather than overwritten.

**Export** shows which table it is on and how many rows it has written. Each
table is read from the server with one query and written as its rows arrive,
so a table with tens of millions of rows never has to fit in memory. A file only
appears under its real name once it is complete, and one table that fails (no
permission, a dropped connection) does not stop the others: the summary names
each failure and why. **Stop**, or closing the dialog, ends the run after the
current batch of rows; the table being written is left out and the finished
files stay.

Into a cloud folder, each table is written to a temporary file on this
computer first, as above, and uploaded the moment it is complete, then the
temporary file is deleted. So the computer holds one table's file at a time,
and the cloud folder only ever sees whole files. A file already in the cloud
folder is skipped unless **Replace files that are already there** is on; when
Octa cannot find out whether one is there, that table fails instead. The
command line and the `export_db_tables` tool take a cloud folder the same way:
`--out-dir s3://bucket/exports/`.

The export only reads, so the database connection needs no **Allow writes**
(a cloud folder needs it on its cloud connection). With a
database table open, the **Export database tables...** shortcut (unbound by
default, see [Shortcuts](../reference/shortcuts.md)) opens the dialog for that
table's schema.

## SQL: server or local

The [SQL panel](sql.md) has a **Run on** picker, on every tab. A
database tab starts on its own connection; any other tab can pick any
saved connection to query that server directly, no library needed:

- **A connection name** (default on a database tab): the query runs on the server, in
  the engine's native SQL dialect, on a background thread. A Cancel
  button appears while it runs, and it works on every engine (see
  [Cancelling a running query](#cancelling-a-running-query)).
- **local DuckDB**: the query runs against the loaded snapshot as
  `data`, exactly like any other tab.

Mutations run on the server report rows affected; they are refused
unless the connection allows writes.

Query results are **streamed and capped** at the initial-load row limit
(Settings > Performance, default 2,000,000), so a `SELECT *` on a huge
table cannot exhaust memory; the row counter notes when the cap was
reached. The CLI lifts it with `--rows N|all`, agents with
`unlimited: true`.

## Joining server tables with local files

Make the connection, or the part of it you need, a
[library](libraries.md): **Add as library...** on a connection, catalog,
schema or table in the Databases sidebar, or **Settings > Libraries**.
With the SQL panel's **Libraries** button on, every editor knows it by the
name you gave it, read-only, and a query joins it with local files, other
libraries and your tabs:

- PostgreSQL, MySQL/MariaDB, Redshift and YugabyteDB are read **live**
  through DuckDB's `postgres` / `mysql` add-ons (installed over the network
  on first use); nothing is copied.
- The other engines (SQL Server, Oracle, CockroachDB, SAP HANA, Snowflake,
  Databricks, BigQuery, ClickHouse, Exasol, Trino, Athena, MongoDB,
  Cassandra, Elasticsearch, OpenSearch, DynamoDB, Cosmos DB, Firestore)
  have no DuckDB add-on, so
  a table is **fetched** the first time a query names it, with only the
  columns the query uses and the conditions it puts on that table, and
  reused while the server says it has not changed. A fetch holds at most
  the initial-load row limit unless the library fetches all rows.

A library connects when a query that uses it runs, or when you open it
in the workspace list to see its tables, never before; library names work
while the SQL panel's **Libraries** button is on (it sets **Run on** to
**Local DuckDB**). You do not even need a table open: the SQL panel opens on an empty tab too
(Analyse > SQL), and a query can join several servers' libraries
directly. Without a table there is simply no `data` in the workspace.
Every result shows a row counter directly above the grid.

The **Write result to DB...** dialog also lists your connections as
targets, writing the current result rows into a server table. A result
from a query run on a connection can also go into a new DuckDB or SQLite
file: Octa writes the rows the server returned, since the query's tables
exist only on that server.

## Saving an open table as a new database table

You do not have to go through SQL. **File > Save to database...** takes
the table in the active tab - a CSV, a Parquet file, an Excel sheet,
anything Octa can open - and writes it into a database as a new table.
The dialog is the one the SQL panel uses, so the targets are the same:
one of your saved connections, or a DuckDB or SQLite file.

For a file, type its path or use **Existing database...** (a file that is
already there; the table is added to it and the file is not replaced) or
**New database...** (a file Octa creates when you press **Write**). A line
under the path says which of the two it is.

Pick a target, a schema and a table name, and a mode:

- **Create** - make a new table, and fail if that name is taken.
- **Replace** - drop any existing table of that name first.
- **Append** - add the rows to a table that already exists. The column
  names have to match, but not their case: a header `id` fills a column
  the server stores as `ID` (Oracle and Snowflake store unquoted names in
  upper case), and the table name is found the same way. When both
  spellings exist, the exact one wins.
- **Update matching rows** - change the rows that are in the table already
  and add the others, see [below](#updating-matching-rows).

The table name is pre-filled from the file name. Column names are
written **exactly as they appear in Octa**, capitals included, so a CSV
with an `FL_DATE` header gets a column called `FL_DATE` and not
`fl_date`. Pending cell edits are included; the file on disk is not
touched.

Two cases are refused rather than half-done. A tab with nothing open has
no table to write. And a tab in [large-file mode](large-files.md) is
showing one page of a much bigger file, so writing it would put a
partial table in your database and report success - use the SQL panel on
that tab instead, which reads the whole file.

A tab that holds only part of its source, a file stopped at the row cap or a
database table with more rows to come, is written as it stands. A banner on the
tab then says how many rows were written, and **Load whole table...** gets the rest.

Writing to a **connection** still needs **Allow writes** switched on for
it, exactly as below.

## Updating matching rows

A file often holds a newer state of rows a database already has: this week's
price list, a corrected export, orders with their new status. **Append** would
add every row again and **Replace** would throw away what only the database
knows. **Update matching rows** does neither. It is the fourth mode of **File >
Save to database...**, the SQL panel's **Write result to DB...** and **Copy to
another connection...**.

1. **Tick the columns to match on**: what names a single row, such as an order
   number, or a customer together with a day. When the table has a primary key,
   its columns are ticked for you.
2. Press **Write**. Octa looks your rows up in the table, compares them, and
   shows how many are **changed**, **new** and **unchanged**. Nothing is
   written yet.
3. Press **Write** again to write the changed and the new rows, or **Cancel**
   to go back.

A row that is the same on both sides is never written. `1.5` and a stored
`1.50` are the same number, and a date is the same as its midnight. Columns
that only the table has keep their values. A copy between connections skips the
question and shows the counts when it is done.

Octa writes nothing at all, and says why, when the data cannot be told apart:

- a key is empty in a row,
- a key is in the data more than once,
- a key matches more than one row of the table (the columns you ticked do not
  name a single row),
- the data has a column the table does not have.

On most engines everything is written in one transaction, so an error leaves
the table as it was. Exasol writes without one, so the rows before the error
stay written. Snowflake, Databricks, BigQuery, Trino and Athena are
written with `MERGE`, 500 rows at a time, and each statement counts on its own.
After an error there, write again: what was already written is then unchanged.
Athena takes `MERGE` only on Iceberg tables, and Trino only where its connector
does. ClickHouse has no way to change single rows, so the mode is greyed for
it.

**Document stores and Cassandra** match on their own id, so there is nothing to
tick: MongoDB, Elasticsearch, OpenSearch and Firestore on `_id`, DynamoDB on
its partition and sort key, Cosmos DB on `id` and the partition key, Cassandra
on the primary key. The data needs those columns. Octa looks up which ids are
there already and shows how many are there and how many are new. It does not
compare them, so every row is written. A document that is there gets your
columns and keeps its other fields.

The target can also be a DuckDB or SQLite file. To change the table you have
open from that same file, edit it and use **Save** instead.

The command line has the same mode as
[`--db-write-mode update`](../cli/databases.md#updating-matching-rows), agents as
[`write_db_table`](../mcp/tools/write_db_table.md#updating-matching-rows) and
[`copy_db_table`](../mcp/tools/copy_db_table.md).

## Names the server wants quoted

Databricks refuses a column or table name such as `my-col` written
without quotes ("The unquoted identifier my-col is invalid"). Octa
reads the name from that error, puts it in backquotes wherever it
appears bare in your query (string literals, comments and names you
already quoted are left alone) and runs the query again. The editor
then shows the adjusted query and the status bar says what happened.
The same happens for `query_db` over MCP and `--db-query` on the
command line.

## Cancelling a running query

The SQL panel's Cancel button stops a running statement on every engine
but Oracle and the document stores:

| Engine                                                    | How it cancels                                          |
|-----------------------------------------------------------|---------------------------------------------------------|
| PostgreSQL, Redshift                                      | Protocol-level cancel request                           |
| CockroachDB, YugabyteDB                                   | Protocol-level cancel request                           |
| SAP HANA                                                  | `ALTER SYSTEM CANCEL SESSION` (needs `SESSION ADMIN`)   |
| Snowflake, Databricks, BigQuery                           | The vendor's cancel API, so the warehouse stops billing |
| ClickHouse                                                | `KILL QUERY` by query id                                |
| MySQL/MariaDB                                             | `KILL QUERY` from a second connection                   |
| Exasol                                                    | `KILL STATEMENT IN SESSION` from a second connection    |
| SQL Server                                                | `KILL` from a second connection                         |
| Oracle                                                    | Not supported: the statement runs to completion         |
| MongoDB, Cassandra                                        | Not supported: the read runs to its end                 |
| Elasticsearch, OpenSearch, DynamoDB, Cosmos DB, Firestore | Not supported: the read runs to its end                 |

Oracle is the exception: killing a session there needs `ALTER SYSTEM`,
a DBA privilege an ordinary connection has no business holding, so the
Cancel button is not offered.

The same Cancel is offered for a **sidebar table read**: while a table
is opening, or while it is fetching the next page as you scroll, the
status bar shows a spinner, what it is doing, and a Cancel button. It
uses the engine's own cancel from the table above, so the warehouse
stops working (and billing) too. The button appears once the statement
is actually running rather than with the spinner, and not at all on
Oracle, so it is never there without something behind it. A cancelled
read leaves the tab as it is, with the rows already in it; reopen the
table from the sidebar to try again.

SQL Server's `KILL` ends the whole session rather than the single
statement and needs the `ALTER ANY CONNECTION` permission, so Octa
reconnects afterwards. Copying a table between servers still runs to
completion.

### Query timeout

**Settings > Databases**, per connection: how many seconds Octa waits
on a query that is making no progress before giving up. Default 60.

The field appears only for **Trino, Athena, Snowflake, Databricks and
BigQuery**, and that is not an oversight. Those five submit a statement
over HTTP and then ask the server, over and over, whether it has
finished, so where to stop asking is Octa's decision to make. The wire
protocols block on a socket inside their driver instead, and hand that
decision to the driver and the server.

It belongs to the connection rather than to one global number because
the right answer differs per server: a warehouse that cold-starts needs
minutes where a Trino cluster answers in seconds. Athena used to allow
a fixed five minutes; if you query Athena over large scans, raise its
connection to match. The server may hold the very first request open
for up to 30 seconds on top of the timeout, which is time Octa spends
waiting rather than polling.

Timing out is never silent: the message names the number of seconds and
points at this setting.

The CLI can set it too, as `query_timeout=` in an
`--add-connection` spec.

## MCP and the assistant

Agents get eight tools:
[`list_db_connections`](../mcp/tools/list_db_connections.md),
[`list_db_tables`](../mcp/tools/list_db_tables.md),
[`db_relationships`](../mcp/tools/db_relationships.md) (the foreign keys
the server declares, read from its catalog without touching a row),
[`query_db`](../mcp/tools/query_db.md) (native-dialect SQL; mutations gated on
Allow writes), [`sync_sql`](../mcp/tools/sync_sql.md) (the SQL that would make
a table match a file, written nowhere),
[`write_db_table`](../mcp/tools/write_db_table.md),
[`copy_db_table`](../mcp/tools/copy_db_table.md) and
[`export_db_tables`](../mcp/tools/export_db_tables.md) (the last three dropped
entirely under `--mcp-read-only`). The in-app [Assistant](chatbot.md) has the
same tools against your saved connections.

On Trino, Snowflake, Databricks and BigQuery the catalog level is a parameter:
`list_db_tables` and `write_db_table` take `catalog`, and
`copy_db_table` takes `source_catalog` and `target_catalog`. Calling
`list_db_tables` on one of those engines without `catalog` returns
`kind: "catalogs"` and the catalog list, so the agent calls it again
with one of them to drill down. Passing a catalog to any other engine
is an error.
