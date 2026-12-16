# `pseudonymize`

**Replace the values of chosen columns by codes** such as `TDZAFJ-04817`, write
the result, and keep a key file that turns the codes back with
[`restore_values`](restore_values.md). Same engine as **Data > Pseudonymise...**
in the app and `octa --pseudonymize`.

This is a **write** tool, so it is removed under `--mcp-read-only`.

## When to use

- A table goes to somebody who may not see the names, and their results have to
  be matched to the names again later.
- Use [`anonymize`](anonymize.md) when nobody needs the real values back.

## Input schema

| Parameter      | Type     | Required? | Default      | Description                                                        |
|----------------|----------|-----------|--------------|--------------------------------------------------------------------|
| `path`         | string   | yes       | (no default) | Path to the source file                                            |
| `columns`      | string[] | yes       | (no default) | Columns whose values become codes; they share one key              |
| `key_file`     | string   | yes       | (no default) | Where the key is written, a zip protected with AES-256             |
| `password_env` | string   | see below | (no default) | Name of the environment variable holding the key file's passphrase |
| `prefix`       | string   | no        | `TDZAFJ`     | What the codes start with                                          |
| `extend_key`   | bool     | no        | `false`      | Keep the codes of the existing key and add new ones                |
| `output_path`  | string   | yes       | (no default) | Where to write the result; the format follows its extension        |
| `unlimited`    | bool     | no        | `false`      | Lift the file-loader row cap so every row is read                  |

## The passphrase never reaches the model

`password_env` is the **name** of a variable, set where the server runs. The
passphrase is in no answer and in no error.

In Octa's own assistant `password_env` can be left out when you had the
passphrase of that key file remembered (**Data > Pseudonymise...**,
**Remember**). It is then read from your computer's keyring inside the tool. The
MCP server never reads the keyring.

## Output

```json
{
  "rows_written": 1200,
  "cells_coded": 2400,
  "new_codes": 1187,
  "key_file": "/data/patients-key.csv.zip",
  "output": "/data/to-send.csv"
}
```

A key file that is already there is refused unless `extend_key` is true. A file
read only in part (the row cap) is refused too; pass `unlimited: true`. Database
files (SQLite / DuckDB / GeoPackage) are not valid sources or targets.

## See also

- In the app: [Pseudonymise Columns](../../usage/pseudonymise.md)
- Command line: [`--pseudonymize`](../../cli/pseudonymize.md)
