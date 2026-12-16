# `copy_db_table`

Copy a table from one saved live-database connection to another, any
engine to any engine.

Between PostgreSQL, MySQL / MariaDB, Redshift and YugabyteDB the rows go
**server to server**: an in-memory DuckDB attaches both servers and moves
the data directly, using binary `COPY` on the PostgreSQL side, with no row
cap. Every other pair streams through Octa in batches. Either way no file
sits in the middle, which makes it the right tool for a large table, where
[`write_db_table`](write_db_table.md) would have to read the source into
memory first.

**Write tool.** Removed from the roster entirely when the server runs
with `--mcp-read-only`.

## Input schema

| Name                | Type              | Meaning                                                                                                                                              |
|---------------------|-------------------|------------------------------------------------------------------------------------------------------------------------------------------------------|
| `source_connection` | string (required) | Connection to read from                                                                                                                              |
| `source_schema`     | string (required) | Source schema (the database name on MySQL)                                                                                                           |
| `source_table`      | string (required) | Source table name                                                                                                                                    |
| `target_connection` | string (required) | Connection to write to                                                                                                                               |
| `target_schema`     | string            | Defaults to `public` on PostgreSQL / Redshift / CockroachDB / YugabyteDB, `main` on a DuckDB or SQLite file, the connection's own database otherwise |
| `target_table`      | string            | Defaults to the source table name                                                                                                                    |
| `mode`              | string            | `create` (default, error if the target exists), `append`, `replace` (DROP + CREATE), `update`                                                        |
| `key`               | string array      | The columns `update` matches rows on. Default: the table's primary key                                                                               |
| `source_catalog`    | string            | Source catalog on Snowflake, Databricks or BigQuery                                                                                                  |
| `target_catalog`    | string            | Target catalog on Snowflake, Databricks or BigQuery                                                                                                  |

## Result

```json
{ "rows_copied": 1284003, "created": true }
```

`mode: "update"` adds `updated`, `inserted` and `unchanged`. It changes the rows
whose `key` is in the target already and adds the others, as described under
[`write_db_table`](write_db_table.md#updating-matching-rows). Such a copy always
goes through Octa in batches, and a key that comes twice in the source is only
noticed within a batch; across two batches the later row wins.

## Two lanes

The fast lane needs DuckDB's native `postgres` and `mysql` extensions on
both ends, so it covers PostgreSQL, MySQL / MariaDB, Redshift and
YugabyteDB, in either direction. The extensions install over the network
the first time they are used, then stay cached. Any other pair (SQL Server,
Oracle, CockroachDB, SAP HANA, the warehouses, ClickHouse, Exasol and the
document stores) reads the source in batches and writes each batch to the target.

A **Cassandra** target takes `append` and `update`, into a table that exists: CQL
creates a table only with a primary key, which Octa cannot choose. A
document store source (**MongoDB**, **Elasticsearch**, **OpenSearch**,
**DynamoDB**, **Cosmos DB**, **Firestore**) is read whole, its top-level
fields becoming columns; what each takes as a target is listed under
[`write_db_table`](write_db_table.md).

## Refusals

- The target connection's **Allow writes** switch must be on.
- Copying a table onto itself (same connection, same schema, same table)
  is refused rather than attempted.

## See also

- [`write_db_table`](write_db_table.md) — any engine, from a file or tab.
- [Database Connections](../../usage/database-connections.md).
- In the app: [Working with Databases](../../usage/working-with-databases.md)
- Command line: [`--db-copy`](../../cli/databases.md#copying-a-table-between-servers)
