# `sepa_transfer`

The rows of a table as payments in a SEPA credit transfer file (`pain.001`)
for online banking. The same engine as the GUI's
[SEPA transfer file](../../usage/sepa-transfer.md) and `octa --sepa`.

A write tool: it is removed under `--mcp-read-only`.

## Input schema

| Name             | Type   | Meaning                                                  |
|------------------|--------|----------------------------------------------------------|
| `path`           | string | The file. May be a cloud URL.                            |
| `open_tab`       | string | Use an open GUI tab instead (name, or `@active`).        |
| `table`          | string | Sheet or table name for multi-table sources.             |
| `out_path`       | string | Where to write the XML file. Required.                   |
| `name`           | string | The column with each payee's name. Required.             |
| `iban`           | string | The column with each payee's IBAN. Required.             |
| `amount`         | string | The column with each amount, in euros. Required.         |
| `bic`            | string | The column with each payee's BIC.                        |
| `reference`      | string | The column with each payment's reference.                |
| `reference_text` | string | One reference for every payment, instead of `reference`. |
| `end_to_end`     | string | The column with each payment's end-to-end ID.            |
| `debtor_name`    | string | The account holder the money leaves. Required.           |
| `debtor_iban`    | string | The IBAN the money leaves. Required.                     |
| `debtor_bic`     | string | The paying bank's BIC, when it wants one.                |
| `date`           | string | Execution date, `YYYY-MM-DD`. Default today.             |
| `version`        | string | `09` (default) or `03`.                                  |

The whole table is read; a table that could be read only in part writes
nothing. The checks are listed under
[SEPA transfer file](../../usage/sepa-transfer.md#checks-first-then-the-file).

## Response shape

A file written:

```json
{
  "written": true,
  "path": "/home/me/pay.xml",
  "version": "pain.001.001.09",
  "payments": 2,
  "total_eur": "19.50"
}
```

Any problem, nothing written. `row` counts from 1 and is `null` for the
paying account or the date:

```json
{
  "written": false,
  "problems": [
    { "row": null, "problem": "The paying IBAN DE00 is not a valid IBAN." },
    { "row": 2, "problem": "In row 2 the amount -5 is not above zero." }
  ]
}
```

## See also

- Command line: [`--sepa`](../../cli/sepa.md)
- In the app: [SEPA transfer file](../../usage/sepa-transfer.md)
