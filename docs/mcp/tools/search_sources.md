# `search_sources`

Looks for text in many places at once: saved database connections, cloud
folders and folders on this computer. Every column of every table and every
file Octa can open is searched.

Read-only, and kept when the server runs with `--mcp-read-only`.

## Two calls: the plan, then the run

Without `confirm: true` nothing runs. The answer is the plan: per connection
the schemas and tables, per folder the files and bytes to download, and how
each billed service there charges. Show it to the user, then call again with
`confirm: true`. In the Octa app's Assistant the user is asked in a window
every time, and `confirm` changes nothing.

## Input schema

| Name         | Type    | Meaning                                                                  |
|--------------|---------|--------------------------------------------------------------------------|
| `query`      | string  | The text to look for (required)                                          |
| `mode`       | string  | `plain` (default, ignores case), `wildcard` (`*`, `?`) or `regex`        |
| `databases`  | array   | `{connection, catalog?, schemas?}`, as in `database_overview`            |
| `cloud`      | array   | Cloud folders as `s3://`, `az://` or `gs://` URLs                        |
| `folders`    | array   | Folders on this computer                                                 |
| `subfolders` | boolean | Read the subfolders of every cloud and local folder too                  |
| `confirm`    | boolean | Run it. Absent or false: answer with the plan only                       |
| `limit`      | integer | Hits in the answer; 0 for all. Default: the server's row limit           |
| `unlimited`  | boolean | Read every row where Octa searches itself, not only the initial-load cap |

At least one of `databases`, `cloud` and `folders` is needed. `regex` with
`databases` is refused: a database server cannot run Octa's regular
expressions.

## How each place is searched

Databases that can search on their server run the same search a database tab
runs and send back the first 1,000 matching rows of each table. SQLite,
MongoDB, Cassandra, Elasticsearch, OpenSearch, DynamoDB, Cosmos DB and
Firestore cannot, so Octa reads each table up to the initial-load cap and
searches it itself; so it does with files. Files larger than the multi-search
file size limit are skipped by name. In the Assistant, cloud folders must be
in a saved connection, and folders on this computer cannot be read (the
Assistant reads open files only).

## Result

```json
{
  "ran": true,
  "hit_count": 2,
  "capped": false,
  "hits": { "columns": [...], "rows": [["crm main.people", 1, "name", "ada"]], "row_count": 2, "truncated": false },
  "problems": []
}
```

`hits` has `source`, `row` (from 1), `column` and `value` (the text around the
match). At most 1,000 hits per table or file and 10,000 in all; `capped` says
the search stopped at 10,000. `problems` names every place not searched in
full, with the reason.

## See also

- In the app: [Multi-search](../../usage/search-and-filter.md#multi-search)
- Command line: [`--search`](../../cli/search.md)
- One file: [`search`](search.md); text in raw files: [`grep_files`](grep_files.md)
