# Databases from the CLI

List, query, write, copy and export tables of a saved database connection
without opening the GUI. The same code runs behind the sidebar, the SQL panel
and the MCP tools, so all of them behave the same way.

Connections are the ones saved under **Settings > Databases** (see
[Database Connections](../usage/database-connections.md)). `--db` takes the
connection's name (case-insensitive) or its id. `octa --list-connections`
prints what is saved, and `--add-connection` / `--remove-connection` manage
them without the Settings dialog: see
[Managing connections](cloud.md#managing-connections).

Every connection is read-only until its **Allow writes** switch is on. That
switch gates `--db-write-table`, `--db-copy` (on the target) and any
mutating `--db-query`; reading, listing, exporting and `--sync-sql` never
write to the server. On a read-only connection `--db-query` only runs a
statement that starts with `SELECT`, `WITH`, `SHOW`, `DESCRIBE` or `EXPLAIN`,
and PostgreSQL, MySQL / MariaDB, ClickHouse and SQL Server hold the
connection read-only on the server too (see
[Writes](../usage/database-connections.md#writes)).

## Listing tables

```bash
octa --db warehouse --db-tables
```

Prints every schema and table the connection can see. The last column, `kind`,
says `table` or `view`:

```text
schema  table        kind
public  customers    table
public  open_orders  view
```

A schema the server
refuses to list (BigQuery refuses a few unlinked datasets of
`bigquery-public-data`) is named in a `warning:` on stderr with the server's
reason, and the rest is still listed.

## Database overview

```bash
octa --db-overview --in-db shop --in-db warehouse/SALES/RAW
octa --db-overview --in-db shop/public --yes --overview-columns -f csv
```

Lists every table of the places named, with its kind, rows, size in bytes,
column count and last change, read from the database's catalogue and never
from the tables themselves. `--overview-columns` prints every column instead,
with its position, type and whether it may be empty. Which figures each engine
keeps is listed under
[Database overview](../usage/database-overview.md#what-each-database-gives).

`--in-db` names a saved connection, `CONNECTION/SCHEMA`, or on an engine with
catalogs `CONNECTION/CATALOG` and `CONNECTION/CATALOG/SCHEMA`; repeat it for
more places. Before anything runs, Octa prints on stderr what it will touch
and how each service there bills, then asks `Start? [y/N]`. `--yes` answers
for you. In a script with no terminal and no `--yes`, nothing runs and the
exit code is 1.

A place that cannot be read is named in a `warning:` and the rest is still
listed. A catalogue answer longer than the initial-load row cap is cut, with a
warning; `--rows all` lifts the cap.

## Querying

```bash
octa --db warehouse --db-query "SELECT * FROM public.users LIMIT 10"
octa --db shop --db-query 'db.orders.find({ status: "A" }).limit(10)'   # MongoDB
octa --db logs --db-query $'GET orders/_search\n{ "size": 5 }'           # Elasticsearch
```

The query runs on the server in the engine's own SQL dialect, not in DuckDB.
MongoDB has no SQL, so on it the query is written in MongoDB's own
language, as `mongosh` writes it, reads only; see
[MongoDB](../usage/database-connections.md#mongodb) for what it reads.
Elasticsearch and OpenSearch also take a search or count in their Query
DSL, as Kibana's Dev Tools writes it; see
[Elasticsearch and OpenSearch](../usage/database-connections.md#elasticsearch-and-opensearch).
Output works like every other action: `-f tsv|csv|json` and `--rows`.

To see the server's plan without running the statement, add `--explain`
(PostgreSQL, YugabyteDB, MySQL / MariaDB, Databricks, BigQuery and
MongoDB; one statement). The
default is the steps in plain words, numbered in the order the server works
through them; `-f json` or `-f csv` gives one row per step. Nothing is
executed.

```bash
octa --db warehouse --db-query "SELECT * FROM public.users WHERE id > 10" --explain -f json
```

In the app: [Explain a query](../usage/sql.md#explain-a-query).

## Writing a file into a table

```bash
octa --db warehouse --db-write-table staging.users users.parquet --db-write-mode replace
```

`--db-write-mode` is `create` (the default: error if the table exists),
`replace` (drop and recreate), `append` (insert into an existing table) or
`update`.

### Updating matching rows

```bash
octa --db warehouse --db-write-table shop.items items.csv \
     --db-write-mode update --db-key id
```

`update` changes the rows whose key is in the table already and adds the
others. A row that is the same on both sides is not written, and columns that
only the table has keep their values. The counts go to stderr:

```text
updated 3, added 5, unchanged 1200 in shop.items
```

`--db-key` names the columns that tell one row from another, several separated
by commas. Without it the table's primary key is used. Snowflake, Databricks,
BigQuery, Trino and Athena report none, so there `--db-key` is needed. The
document stores and Cassandra match on their own id and take no other key; they
do not compare, so no `unchanged` is printed. ClickHouse has no `update`.

Nothing is written, and the exit code is not 0, when a key is empty, comes
twice in the file or matches more than one row of the table. Unlike the app, the
command line does not ask first. More on it under
[Updating matching rows](../usage/working-with-databases.md#updating-matching-rows).

## Catalogs

Trino, Snowflake, Databricks and BigQuery have a catalog level above the
schema. Pass it with `--db-catalog`:

```bash
# list the catalogs
octa --db warehouse --db-tables

# list the tables inside one
octa --db warehouse --db-tables --db-catalog sales_prod

# write into a table in one
octa --db warehouse --db-write-table analytics.daily \
     --db-catalog sales_prod rows.parquet
```

Without `--db-catalog`, `--db-tables` on those engines lists the catalogs
rather than recursing into every schema of every catalog. On the other
engines `--db-catalog` is an error, because they have no catalog level.

## Copying a table between servers

```bash
octa --db source_conn --db-copy analytics.orders \
     --db-copy-to target_conn \
     --db-copy-target reporting.orders \
     --db-write-mode replace
```

The target table defaults to the source schema and table, so
`--db-copy-target` is optional. On an engine with catalogs, name them with
`--db-catalog` (source) and `--db-copy-target-catalog` (target). The target
connection's **Allow writes** switch must be on. `--db-write-mode update` with
`--db-key` works here too. PostgreSQL, MySQL/MariaDB,
Redshift and YugabyteDB copy directly server to server; the other engines stream through
Octa, exactly as the dialog's two lanes do (see
[Copying a table between servers](../usage/working-with-databases.md#copying-a-table-between-servers)).

## Exporting tables to files

```bash
# every table of the schema, as Parquet
octa --db warehouse --db-export sales --out-dir ./dump

# two tables as CSV, replacing files that are already there
octa --db warehouse --db-export sales --db-export-tables orders,customers \
     --out-dir ./dump --to csv --overwrite
```

`--to` takes `parquet` (the default), `csv`, `tsv` or `jsonl`. Without
`--db-export-tables` every table of the schema is exported; on an engine with
catalogs, name the catalog with `--db-catalog`. A file that is already there
is skipped unless `--overwrite`. Each table prints one line on stderr (rows
written, skipped or why it failed), and the exit code is 1 when any table
failed. CSV uses the write options from the settings file, like
[`--convert`](convert.md).

## Generating the sync SQL

`--sync-sql` answers a different question from `--db-query`: what SQL would
make this server table match this file? It reads the table, compares it on the
key columns you name, and prints one transaction. Nothing is written.

```bash
octa --sync-sql users.csv --db prod --sync-table public.users --sync-on id > change.sql
```

The script goes to stdout and the counts to stderr, so it pipes straight into a
file or into `psql`. This is the headless twin of the GUI's **File > Save SQL**,
and both call the same renderer, so a script reviewed here and a write-back
applied there cannot drift apart.

Numbers are compared as numbers, so a file's `120.50` and a `numeric(12,2)`
column's `120.50` do not produce a phantom UPDATE, and neither do true and the
1 SQLite keeps for it. Text is compared letter by letter, so `0007` and `7` are
a change. An empty text and no value count as the same. Columns present only in the
file are reported and skipped; this never emits `ALTER TABLE`.

## Query timeout

Trino, Athena, Snowflake, Databricks and BigQuery give up on a query that makes
no progress after the connection's timeout (default 60 seconds). Set it with
`query_timeout=` in an `--add-connection` spec; see
[Query timeout](../usage/working-with-databases.md#query-timeout).

## See also

- In the app: [Database Connections](../usage/database-connections.md),
  [Working with Databases](../usage/working-with-databases.md),
  [Database overview](../usage/database-overview.md), and
  [Load a file into a database](../usage/cloud-storage.md#load-a-file-into-a-database)
- MCP: [`list_db_connections`](../mcp/tools/list_db_connections.md),
  [`list_db_tables`](../mcp/tools/list_db_tables.md),
  [`database_overview`](../mcp/tools/database_overview.md),
  [`query_db`](../mcp/tools/query_db.md),
  [`write_db_table`](../mcp/tools/write_db_table.md),
  [`copy_db_table`](../mcp/tools/copy_db_table.md),
  [`export_db_tables`](../mcp/tools/export_db_tables.md),
  [`sync_sql`](../mcp/tools/sync_sql.md)
- [Man page](man-page.md) for every flag
