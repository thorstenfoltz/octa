# `--union`

Stack two or more tabular files into one output table, reconciling
differing schemas, and print the result to stdout.

```
octa --union FILE --union-file FILE2 [--union-file FILE3 ...] \
     [--union-drop COL]... [--union-cast COL=TYPE]... [--union-ignore-case]
     [-f tsv|json|csv]
```

The positional `FILE` plus every `--union-file` value form the input list
(at least two files total).

## How it works

The result has the union of all input columns. Columns missing from a file
are filled with empty cells for its rows. Mixed numeric types widen to a
common number type, dates and times in two time zones become UTC; otherwise
the column falls back to text.

- `--union-drop COL` omits a column from the output (repeatable).
- `--union-cast COL=TYPE` overrides a column's target Arrow type, e.g.
  `--union-cast amount=Float64` (repeatable). `date`, `timestamp` and `bool`
  work as type names, and `time` and `duration` name the clock-time and
  amount-of-time types (`--union-cast worked=duration`). The values are
  converted; when one does not read as the type, the column stays text.
  A Time column read in microseconds in one file and nanoseconds in another
  merges into the finer unit.
- `--union-ignore-case` treats column names differing only in case as one
  column, so `Amount` and `amount` merge. Off by default; the first spelling
  encountered names the output column.

## Examples

```
octa --union jan.csv --union-file feb.csv --union-file mar.csv -f csv > q1.csv
octa --union a.parquet --union-file b.parquet --union-drop notes
```

## See also

- [`--join`](join.md): match rows on a key instead of stacking them.
- [Union Tables](../usage/union-tables.md) (GUI) and the
  [`union_tables`](../mcp/tools/union_tables.md) MCP tool.
