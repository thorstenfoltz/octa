# `--dedupe`

Remove duplicate rows from a file and print the result to stdout. The input
file is never modified.

```
octa --dedupe FILE [--dedupe-on COL[,COL,...]] [--dedupe-keep first|last] \
     [-f tsv|json|csv]
octa --dedupe FILE [--dedupe-on COL[,COL,...]] --dedupe-merge \
     [--dedupe-rule COL=RULE]... [--dedupe-newest-by COL] [-f tsv|json|csv]
```

## How it works

Without `--dedupe-on` the whole row is the duplicate key. With it, only the
named columns form the key, so rows sharing those values collapse to one.
`--dedupe-keep` (default `first`) chooses which occurrence survives.

A one-line summary (input rows, duplicates removed, output rows) is printed
to stderr. In a number column a number counts by its value, so `1`, `1.0`
and `1.00` are equal; in a text column the text has to match.

## Merging instead of dropping

`--dedupe-merge` turns each group of duplicates into one row instead of
keeping one and dropping the rest. Every column takes its first filled value
(empty cells are skipped) unless a `--dedupe-rule COL=RULE` names it. The flag
repeats, one per column. The rules:

| Rule              | What the merged row gets                                    | Columns                                   |
|-------------------|-------------------------------------------------------------|-------------------------------------------|
| `first` (default) | the first value that is not empty                           | any                                       |
| `last`            | the last value that is not empty                            | any                                       |
| `newest`          | the value of the newest row that has one                    | any, needs `--dedupe-newest-by`           |
| `common`          | the value seen most often; on a tie, the one seen first     | any                                       |
| `largest`         | the largest number, the latest date or the longest time     | numbers, dates, times, durations          |
| `smallest`        | the smallest number, the earliest date or the shortest time | numbers, dates, times, durations          |
| `sum`             | all the numbers added up, exactly                           | numbers                                   |
| `longest`         | the value with the most characters                          | any                                       |
| `all`             | every different value, joined with a comma and a space      | any; a number or date column becomes text |

`--dedupe-newest-by COL` names the date or number column that says which row
is the newest. A rule that does not fit its column is an error naming the
column, and nothing is printed. Rows whose key cells are all empty are never
merged. `--dedupe-merge` does not go with `--dedupe-keep`, and `--dedupe-rule`
and `--dedupe-newest-by` need `--dedupe-merge`. The stderr summary says how
many rows were merged into how many.

## Examples

```
octa --dedupe people.csv -f csv > unique.csv
octa --dedupe people.csv --dedupe-on email --dedupe-keep last
octa --dedupe orders.csv --dedupe-on customer --dedupe-merge \
     --dedupe-rule amount=sum --dedupe-rule city=newest --dedupe-newest-by seen
```

## See also

- In the app: [Find duplicates](../usage/editing.md#find-duplicates) (drop
  mode) and [Merging duplicates](../usage/editing.md#merging-duplicates).
- The [`drop_duplicates`](../mcp/tools/drop_duplicates.md) MCP tool.
- MCP: [`find_duplicates`](../mcp/tools/find_duplicates.md)
