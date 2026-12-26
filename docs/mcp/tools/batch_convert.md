# `batch_convert`

Convert several files into one target format in a single run. The same engine
that backs the GUI Batch convert dialog and CLI `--batch-convert`.

**Write tool**: it creates files, so it is removed under `--mcp-read-only` and
refused for a chat profile without **Allow writes**.

## When to use

- Normalise a directory of mixed exports into one format before analysis.
- Turn a pile of CSVs into Parquet in one call rather than N `convert` calls.

## Input schema

| Parameter    | Type     | Required? | Default | Description                                                                                                              |
|--------------|----------|-----------|---------|--------------------------------------------------------------------------------------------------------------------------|
| `inputs`     | string[] | yes       |         | Source file paths                                                                                                        |
| `out_dir`    | string   | yes       |         | Directory the outputs go into. Created if absent                                                                         |
| `to`         | string   | yes       |         | Target extension without a dot (`parquet`, `csv`, `json`, ...)                                                           |
| `overwrite`  | bool     | no        | `false` | Replace outputs that already exist. Default: skip them                                                                   |
| `time_zones` | string   | no        | `lose`  | What becomes of a time zone the target cannot hold: `lose`, `text` or `column`, as on [`convert`](convert.md#time-zones) |

## Response shape

```json
{
  "converted": 2,
  "failed": 1,
  "skipped": 0,
  "items": [
    {
      "input": "/data/a.csv",
      "output": "/out/a.parquet",
      "status": "done",
      "rows": 1200,
      "error": null,
      "damage": null,
      "time_zones_lost": [],
      "cells_left_empty": []
    },
    {
      "input": "/data/c.csv",
      "output": "/out/c.parquet",
      "status": "failed",
      "rows": null,
      "error": "unsupported encoding",
      "damage": null,
      "time_zones_lost": [],
      "cells_left_empty": []
    }
  ]
}
```

`damage` says what is wrong with an input that is damaged or cut short but still
opened (see [Damaged files](../../usage/damaged-files.md)); the output then holds
what could be read. `time_zones_lost` names the columns whose time zone an output does not hold,
`cells_left_empty` the columns with
[values it has no place for](../limits-and-truncation.md). Both are empty when
nothing was lost.

One failed file does not stop the run: the rest still convert, and the item
carries the reason.

## Example call

```json
{
  "name": "batch_convert",
  "arguments": {
    "inputs": ["/data/a.csv", "/data/b.csv"],
    "out_dir": "/tmp/out",
    "to": "parquet"
  }
}
```

## Notes

Outputs are named `<out_dir>/<input stem>.<to>`; colliding stems get `_2`,
`_3` suffixes so a run cannot overwrite its own earlier output. Gzip and zstd
inputs decompress automatically. Multi-table sources convert their first table
only, and files convert sequentially.

**Past the row cap.** A file that stops at the cap is written up to it, and the answer
carries `initial_load_capped` and an `initial_load_note`. It is never written over
itself: that item fails and the file stays as it was.

## See also

- [`convert`](convert.md): a single file, with more control over the target.
- [`partition_table`](partition_table.md): split one table into many files.
- In the app: [Batch Convert](../../usage/batch-convert.md)
- Command line: [`--batch-convert`](../../cli/batch-convert.md)
