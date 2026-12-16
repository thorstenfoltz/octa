# `restore_values`

**Turn the codes [`pseudonymize`](pseudonymize.md) wrote back into the real
values** and write the result. Same engine as **Data > Put real values back...**
in the app and `octa --restore-values`.

This is a **write** tool, so it is removed under `--mcp-read-only`.

## When to use

- A table with codes came back with results in it, and the names belong in it
  again.

## Input schema

| Parameter      | Type     | Required? | Default      | Description                                                        |
|----------------|----------|-----------|--------------|--------------------------------------------------------------------|
| `path`         | string   | yes       | (no default) | Path to the file holding the codes                                 |
| `columns`      | string[] | yes       | (no default) | Columns holding codes                                              |
| `key_file`     | string   | yes       | (no default) | The key file `pseudonymize` wrote                                  |
| `password_env` | string   | see there | (no default) | Name of the environment variable holding the key file's passphrase |
| `output_path`  | string   | yes       | (no default) | Where to write the result; the format follows its extension        |
| `unlimited`    | bool     | no        | `false`      | Lift the file-loader row cap so every row is read                  |

The passphrase is handled as in
[`pseudonymize`](pseudonymize.md#the-passphrase-never-reaches-the-model).

## Output

```json
{
  "rows_written": 1200,
  "cells_restored": 2400,
  "unknown_cells": 0,
  "output": "/data/results-named.csv"
}
```

`unknown_cells` counts filled cells that hold no code from this key. They stay
as they are.

!!! note "The answer holds no values, the file does"
    The tool does not return the real values. They are in the file it wrote, so
    a model that reads that file afterwards sees them.

## See also

- In the app: [Pseudonymise Columns](../../usage/pseudonymise.md#put-the-real-values-back)
- Command line: [`--restore-values`](../../cli/pseudonymize.md)
