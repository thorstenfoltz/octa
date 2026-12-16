# `--pseudonymize` and `--restore-values`

Swap the values of the named columns for codes such as `TDZAFJ-04817`, keep the
key that knows which code stands for which value, and print the table to stdout.
`--restore-values` turns the codes back. The input file is never modified.

```
octa --pseudonymize COL,COL,... FILE --key-file KEY --password-env VAR
     [--prefix TEXT] [--extend-key] [-f tsv|json|csv]
octa --restore-values COL,COL,... FILE --key-file KEY --password-env VAR
     [-f tsv|json|csv]
```

All named columns share one key, so a value gets the same code wherever it
stands. Empty cells stay empty.

| Flag             | Required? | What it does                                                                 |
|------------------|-----------|------------------------------------------------------------------------------|
| `--key-file`     | yes       | The key: a zip protected with AES-256                                        |
| `--password-env` | yes       | Name of the environment variable that holds the passphrase of the key file   |
| `--prefix`       | no        | What the codes start with, `TDZAFJ` by default                               |
| `--extend-key`   | no        | Keep the codes of the key that is there and add new ones for values it lacks |

The passphrase is taken from the environment, never from the command line, which
would leave it in the shell history. It appears in no message.

Without `--extend-key` a key file that is already there is refused, because
overwriting it would leave every table it coded without a way back. With it, the
key keeps the prefix it was made with.

## Examples

```
export OCTA_KEY_PW='correct horse battery'
octa --pseudonymize name,email patients.csv \
  --key-file patients-key.csv.zip --password-env OCTA_KEY_PW -f csv > to-send.csv

# next month, with the same codes for the same people
octa --pseudonymize name,email patients-may.csv --extend-key \
  --key-file patients-key.csv.zip --password-env OCTA_KEY_PW -f csv > to-send-may.csv

# the file came back with results in it
octa --restore-values name,email results.csv \
  --key-file patients-key.csv.zip --password-env OCTA_KEY_PW -f csv > results-named.csv
```

How many new codes there were, and how many cells `--restore-values` found no
code in, goes to stderr.

Both read the whole file, whatever the row limit in Settings. `--rows` limits
them.

## See also

- In the app: [Pseudonymise Columns](../usage/pseudonymise.md)
- MCP: [`pseudonymize`](../mcp/tools/pseudonymize.md) and
  [`restore_values`](../mcp/tools/restore_values.md)
- Scramble values for good: [`--anonymize`](anonymize.md)
