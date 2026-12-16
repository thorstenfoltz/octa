# `--search`

```bash
octa --search TEXT [--search-mode plain|wildcard|regex] \
     [--in-db CONNECTION[/SCHEMA]] [--in-cloud URL] [--in-folder PATH] \
     [--recursive] [--yes] [-f tsv|json|csv]
```

Looks for TEXT in every column of every table and file in the places named:
saved database connections (`--in-db`), cloud folders (`--in-cloud`) and
folders on this computer (`--in-folder`), each as often as you like.
`--recursive` reads the subfolders of every folder too.

Before anything runs, Octa prints on stderr what it will search: tables per
connection, files and bytes to download per folder, how each billed service
there charges. Then it asks `Start? [y/N]`. `--yes` answers for you. In a
script with no terminal and no `--yes`, nothing runs and the exit code is 1.

## How each place is searched

- **Databases that search on their server** (PostgreSQL, MySQL, DuckDB and
  the other SQL engines) run the same search a database tab runs and send back
  the first 1,000 matching rows of each table.
- **SQLite, MongoDB, Cassandra, Elasticsearch, OpenSearch, DynamoDB, Cosmos DB
  and Firestore** cannot, so Octa reads each table up to the initial-load row
  cap and searches the rows itself. `--rows all` reads every row. DynamoDB,
  Cosmos DB and Firestore charge for every read. A table searched only in
  part is named in a `warning:`.
- **Files** Octa can open are read up to the same cap. Files larger than the
  multi-search file size limit in Settings are skipped and named. Cloud files
  are downloaded first, several at once.

`--search-mode wildcard` matches `*` and `?`; `regex` takes a regular
expression and cannot search a database, so it is refused with `--in-db`.

## Output

One row per hit, at most 1,000 per table or file and 10,000 in all:

```text
source              row  column  value
crm public.people   1    email   ada@example.org
~/exports/a.csv     12   name    Ada Lovelace
```

`row` counts from 1. In a database that searched on its server it is the
n-th matching row, not the row's place in the table.

## Examples

```bash
octa --search "Lovelace" --in-db crm --in-folder ~/exports --recursive
octa --search "INV-2026-*" --search-mode wildcard --in-cloud s3://billing/2026/ --yes -f json
```

## See also

- In the app: [Multi-search](../usage/search-and-filter.md#multi-search)
- MCP: [`search_sources`](../mcp/tools/search_sources.md)
- [`--db-overview`](databases.md#database-overview), [`--pii-map`](pii-map.md)
