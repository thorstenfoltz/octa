# `--sepa`

Write the rows of a file as payments into a SEPA credit transfer file
(`pain.001`) for online banking. Every row is checked first; with any problem
nothing is written, every problem is listed with its row number and the exit
code is 1. The same engine as **File > SEPA transfer file...**; see
[SEPA transfer file](../usage/sepa-transfer.md).

```sh
octa --sepa payments.csv --sepa-out payments.xml \
  --sepa-name payee --sepa-iban iban --sepa-amount amount \
  --sepa-reference reference --sepa-end-to-end invoice \
  --debtor-name "Example Ltd" --debtor-iban "DE89 3704 0044 0532 0130 00"
```

## Flags

| Flag                    | Required? | Description                                                         |
|-------------------------|-----------|---------------------------------------------------------------------|
| `--sepa`                | yes       | The file.                                                           |
| `--sepa-out`            | yes       | Where to write the XML file.                                        |
| `--sepa-name`           | yes       | The column with each payee's name.                                  |
| `--sepa-iban`           | yes       | The column with each payee's IBAN.                                  |
| `--sepa-amount`         | yes       | The column with each amount, in euros.                              |
| `--debtor-name`         | yes       | The account holder the money leaves.                                |
| `--debtor-iban`         | yes       | The IBAN the money leaves.                                          |
| `--debtor-bic`          | no        | The paying bank's BIC, when it wants one.                           |
| `--sepa-bic`            | no        | The column with each payee's BIC.                                   |
| `--sepa-reference`      | no        | The column with each payment's reference (up to 140 characters).    |
| `--sepa-reference-text` | no        | One reference for every payment, instead of `--sepa-reference`.     |
| `--sepa-end-to-end`     | no        | The column with each payment's end-to-end ID (up to 35 characters). |
| `--sepa-date`           | no        | The execution date, `YYYY-MM-DD`. Default today.                    |
| `--sepa-version`        | no        | `09` (default, `pain.001.001.09`) or `03`.                          |

The whole file is read, past the usual row cap, since a payment file made from
part of a table would be wrong. Every row is paid, in file order; a row with
no name, IBAN and amount is skipped. The checks and the character set are
described under [SEPA transfer file](../usage/sepa-transfer.md#checks-first-then-the-file).

## Output

On success, one line on stdout and the path on stderr:

```text
Transfer file written. Payments 4, total 16344.40 EUR.
```

With problems, exit code 1 and the list on stderr, nothing written:

```text
error: --sepa: nothing written, 2 problem(s):
In row 2 the IBAN NL91ABNA0417164301 is not a valid IBAN.
In row 3 the amount 12.345 has more than two decimals.
```

## See also

- MCP: [`sepa_transfer`](../mcp/tools/sepa_transfer.md)
- In the app: [SEPA transfer file](../usage/sepa-transfer.md)
