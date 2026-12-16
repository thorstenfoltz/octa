# `database_overview`

Every table and every column of whole databases, read from each database's
catalogue and never from the tables themselves: kind, rows, size in bytes,
column count and last change per table; position, type and whether it may be
empty per column.

Read-only, and kept when the server runs with `--mcp-read-only`.

## Two calls: the plan, then the run

Without `confirm: true` nothing runs. The answer is the plan: every connection,
how many schemas and tables it would read, and how each service there bills
(`bytes_scanned` for BigQuery and Athena, with BigQuery's dry-run figure in
`billed_bytes`; `compute_time` for Snowflake and Databricks; `per_request` for
DynamoDB, Cosmos DB and Firestore). Show it to the user, then call again with
`confirm: true`.

Octa cannot tell whether a person agreed: over MCP, `confirm: true` is the
client's word for it. In the Octa app's Assistant the user is asked in a
window every time, and `confirm` changes nothing.

## Input schema

| Name        | Type             | Meaning                                                               |
|-------------|------------------|-----------------------------------------------------------------------|
| `databases` | array (required) | The places to read, each `{connection, catalog?, schemas?}`           |
| `confirm`   | boolean          | Run it. Absent or false: answer with the plan only                    |
| `limit`     | integer          | Rows of each answer table; 0 for all. Default: the server's row limit |

In each place, `connection` is a saved connection's name or id, `catalog` is
required on Trino, Snowflake, Databricks and BigQuery and refused
elsewhere, and `schemas` left out means every schema.

## Result

```json
{
  "ran": true,
  "tables": { "columns": [...], "rows": [["shop", null, "main", "items", "table", 2, false, 12288, 2, null]], "row_count": 1, "truncated": false },
  "columns": { "columns": [...], "rows": [["shop", null, "main", "items", "id", 1, "INTEGER", false]], "row_count": 2, "truncated": false },
  "problems": [],
  "cut": false
}
```

The tables table has `connection`, `catalog`, `schema`, `table`, `kind`,
`rows`, `rows_exact`, `size_bytes`, `columns`, `last_changed`; the columns
table `connection`, `catalog`, `schema`, `table`, `column`, `position`, `type`,
`nullable`. A figure the engine does not keep is `null`. `problems` names every
place that could not be read in full; the others are still in the tables.
`cut` is true when a catalogue answer stopped at the initial-load row cap.

## See also

- In the app: [Database overview](../../usage/database-overview.md)
- Command line: [`--db-overview`](../../cli/databases.md#database-overview)
- [`list_db_tables`](list_db_tables.md), [`db_relationships`](db_relationships.md)
