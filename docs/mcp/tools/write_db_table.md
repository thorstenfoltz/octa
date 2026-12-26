# `write_db_table`

Write a table into a saved live-database connection.

The source is a file or an open tab; the target is a schema and table on
the server. Use it to land a cleaned or converted result somewhere other
tools can reach.

**Write tool.** Removed from the roster entirely when the server runs
with `--mcp-read-only`.

## Input schema

| Name         | Type              | Meaning                                                                                      |
|--------------|-------------------|----------------------------------------------------------------------------------------------|
| `connection` | string (required) | Saved connection name or id                                                                  |
| `schema`     | string (required) | Target schema (`public`, `dbo`, or the database name on MySQL)                               |
| `table`      | string (required) | Target table name                                                                            |
| `mode`       | string            | `create` (default, error if the table exists), `append`, `replace` (DROP + CREATE), `update` |
| `key`        | string array      | The columns `update` matches rows on. Default: the table's primary key                       |
| `path`       | string            | Source file, any supported format. Cloud URLs included                                       |
| `open_tab`   | string            | Source open tab (in-GUI assistant only): `@active`, a tab name, or `#2`                      |
| `catalog`    | string            | Top namespace level on Trino, Snowflake, Databricks and BigQuery. An error elsewhere         |

Give exactly one of `path` or `open_tab`.

## Result

```json
{ "rows_written": 4821, "created": true }
```

With `mode: "update"` the answer also says how the rows split:

```json
{ "rows_written": 8, "created": false, "updated": 3, "inserted": 5, "unchanged": 1200 }
```

## Updating matching rows

`mode: "update"` changes the rows whose `key` is in the table already and adds
the others. A row that is the same on both sides is not written, and columns
that only the table has keep their values. `key` defaults to the table's
primary key; Snowflake, Databricks, BigQuery, Trino and Athena report none, so
name it there. Nothing is written when a key is empty, comes twice in the data
or matches more than one row of the table. The document stores and Cassandra
match on their own id, take no other `key`, and leave `unchanged` out, since
they do not compare. ClickHouse has no `update`.

## The write is gated

Refused unless the connection's **Allow writes** switch is on. That
switch is off by default and is per connection, so a read-only reporting
connection cannot be written to by accident — check it first with
[`list_db_connections`](list_db_connections.md).

`replace` drops the existing table before recreating it. There is no
undo on a live server: prefer `create` when the table should not already
exist, and let the error tell you when it does.

## Types

Columns are created from the source's Arrow types through the same
dialect mapping [`export_schema`](export_schema.md) uses, so the DDL
matches what that tool would have rendered for the engine. Identifiers
are quoted in the `CREATE` and the `INSERT` identically, so a column with
a capital letter or a space survives the round trip.

Some engines differ:

- **MongoDB**: the schema is the database and the table a collection.
  `create` needs a collection that does not exist yet, `replace` drops it
  first. Each row becomes a document; a nested value read from MongoDB goes
  back as the object or array it was, and an `_id` column of 24 hex digits
  as an ObjectId.
- **Cassandra**: `append` and `update`, into a table that exists, since CQL creates
  a table only with a primary key Octa cannot choose. An insert whose key
  exists replaces that row, and there is no transaction: rows written
  before an error stay.
- **Elasticsearch, OpenSearch**: the table is an index under the schema
  `main`. An `_id` column becomes the document id. `replace` deletes the
  index first.
- **Amazon DynamoDB**: `create` makes an on-demand table keyed on the
  column `id`, else the first column; `append` keeps the table's own key;
  `replace` deletes the table and makes it again. An item whose key exists
  is replaced, and a row without its key is refused before anything is
  sent.
- **Azure Cosmos DB**: the schema is the database and the table a
  container. `create` partitions a new container on `/id`. Each row
  creates its document or replaces the one with the same `id`, stored as
  text; a row without one gets a random id.
- **Google Firestore**: the schema is the database (`(default)`) and the
  table a collection. An `_id` column becomes the document id. `create`
  needs an empty collection, `replace` deletes its documents first.

## See also

- [`copy_db_table`](copy_db_table.md) — server to server, no file in the middle.
- [`sync_sql`](sync_sql.md) — get the SQL for review instead of writing.
- [Database Connections](../../usage/database-connections.md).
- In the app: [Working with Databases](../../usage/working-with-databases.md), [Load a file into a database](../../usage/cloud-storage.md#load-a-file-into-a-database)
- Command line: [`--db-write-table`](../../cli/databases.md#writing-a-file-into-a-table)
