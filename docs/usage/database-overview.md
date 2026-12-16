# Database overview

Every table and every column of the databases you pick, in two tabs: what kind
each table is, how many rows and bytes it holds, how many columns it has and
when it last changed; and for every column its position, type and whether it
may be empty. Octa reads this from each database's own catalogue, never from
the tables, so a warehouse with ten thousand tables answers in a few
statements.

Open it from **Analyse -> Database overview...**, or right-click a connection,
catalog or schema in the Databases sidebar and choose **Overview as table...**.

## Where to look

The window lists your saved database connections. Tick a whole connection, or
expand it and tick single schemas (on Trino, Snowflake, Databricks and BigQuery,
tick a catalog or schemas inside one: the whole connection can mean every
project an account sees, so its box is greyed). A tick on a connection
or catalog includes everything inside it. Expanding a connection lists it the
way the sidebar does, and nothing connects before you expand or press
**Next**.

## Before running

**Next** lists what the run will touch: how many schemas and tables on how
many connections, any connection that could not be reached, and how each
service there bills:

- BigQuery and Athena bill by the data a query reads. For BigQuery, Octa asks
  the service for a dry run first and shows the figure it gives.
- Snowflake and Databricks bill by the time the warehouse runs, and the run
  may start a stopped warehouse.
- DynamoDB, Cosmos DB and Firestore bill per request.

Nothing runs until you press **Start**, every time. **Back** returns to the
ticks, **Cancel** closes the window. While it runs, **Stop** ends it after the
statement in flight, and you still get what was read so far.

## The two tabs

**Overview tables** has one row per table or view: `connection`, `catalog`,
`schema`, `table`, `kind`, `rows`, `rows_exact`, `size_bytes`, `columns`,
`last_changed`. **Overview columns** has one row per column: `connection`,
`catalog`, `schema`, `table`, `column`, `position`, `type`, `nullable`. Both
are ordinary tabs: sort, filter, chart or save them like any table.

A place that could not be read in full is named above both tabs with the
database's reason; the others are still listed.

## What each database gives

Where a database keeps no figure, the cell is empty. Octa never counts rows
itself, because that would read every table.

| Database                        | Rows                                   | Size               | Last change                   |
|---------------------------------|----------------------------------------|--------------------|-------------------------------|
| PostgreSQL                      | estimate, after the table was analysed | data and indexes   | -                             |
| YugabyteDB                      | estimate, after the table was analysed | -                  | -                             |
| CockroachDB                     | -                                      | -                  | -                             |
| Redshift                        | estimate                               | in whole megabytes | -                             |
| MySQL / MariaDB                 | estimate on InnoDB                     | data and indexes   | last update, where it is kept |
| SQL Server                      | from the partitions                    | allocated pages    | last change to its definition |
| Oracle                          | as of the last statistics run          | -                  | last change to its definition |
| Snowflake                       | exact                                  | yes                | last change                   |
| BigQuery                        | yes                                    | yes                | last change                   |
| ClickHouse                      | exact on MergeTree tables              | yes                | last change to its definition |
| Exasol                          | exact                                  | raw size           | last commit                   |
| SAP HANA                        | exact                                  | yes                | -                             |
| DuckDB                          | estimate                               | -                  | -                             |
| SQLite                          | -                                      | -                  | -                             |
| Trino, Athena, Databricks       | -                                      | -                  | -                             |
| MongoDB                         | documents                              | storage size       | -                             |
| Elasticsearch, OpenSearch       | documents                              | primary shards     | -                             |
| DynamoDB                        | items, refreshed about every six hours | yes                | -                             |
| Cassandra, Cosmos DB, Firestore | -                                      | -                  | -                             |

`rows_exact` is true where the figure is exact (Snowflake, ClickHouse, Exasol,
SAP HANA). Cassandra keeps no nullability, so its `nullable` is empty.

A catalogue answer longer than the initial-load row cap (Settings) is cut,
and the tabs say so; raise the cap to see everything.

## See also

- Command line: [`--db-overview`](../cli/databases.md#database-overview)
- MCP and the Assistant: [`database_overview`](../mcp/tools/database_overview.md)
- [Database Connections](database-connections.md),
  [Relationship Map](relationship-map.md)
