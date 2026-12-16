# SEPA transfer file

**File > SEPA transfer file...** writes the rows of a table as payments into a
SEPA credit transfer file: the XML file (ISO 20022 `pain.001`) that online
banking imports to send a batch of euro bank transfers at once. One row is one
payment. The table itself is never changed.

## The dialog

The upper half is the account the money leaves:

| Field          | What it does                                                                                                      |
|----------------|-------------------------------------------------------------------------------------------------------------------|
| Account holder | The name on that account.                                                                                         |
| IBAN           | Its IBAN, with or without spaces.                                                                                 |
| BIC            | Its bank's BIC. Leave it empty unless your bank asks for one; SEPA banks have not needed it since 2016.           |
| Execution date | The day the bank should make the payments. Today to start with; any date layout Octa reads, such as `2026-12-04`. |
| Format         | `pain.001.001.09`, the current one, or `pain.001.001.03` for a bank that does not take the newer one yet.         |

The lower half says where each part of a payment comes from:

| Field         | Required? | What it does                                                                          |
|---------------|-----------|---------------------------------------------------------------------------------------|
| Payee         | yes       | Each payee's name.                                                                    |
| Payee IBAN    | yes       | Each payee's IBAN.                                                                    |
| Amount in EUR | yes       | Each amount in euros.                                                                 |
| Payee BIC     | no        | Each payee's BIC, only when the bank wants one.                                       |
| Reference     | no        | The text the payee sees with the payment, up to 140 characters.                       |
| End-to-end ID | no        | An ID the banks pass on to the payee, such as an invoice number, up to 35 characters. |

Each of them is a column, or **Same for every row** with a value typed beside
it, so a table of invoices to one supplier pays them all to one name and IBAN.
The dialog starts on the columns whose names say what they hold (`iban`,
`amount`, `payee`, `name`, `reference`, `bic`).

It pays the rows the table shows, top to bottom: a filter, a search or hidden
rows leave rows out, and the note under the fields says how many are paid. A
row with no payee, IBAN and amount at all is a blank line and is skipped.

## Checks first, then the file

**Save file...** checks every row before anything is written:

- every IBAN by its check digits (spaces and dashes are fine);
- every BIC has 8 or 11 characters;
- every amount is above zero, has at most two decimals and is at most
  999,999,999.99. Text amounts such as `1.234,50`, `12,00 €` or `EUR 0,10`
  are read, with the decimal comma or point settled over the whole column, as
  on load;
- names have at most 70 characters, references 140 and end-to-end IDs 35,
  counted after the text is written in the SEPA character set (below);
- the execution date is not in the past.

With any problem nothing is written. Every problem is listed, with the row
number the table shows, so one pass fixes them all. Only when all is well does
the save dialog ask where the file goes.

## The SEPA character set

Banks take only the letters a to z and A to Z, the digits, the space and
`/ - ? : ( ) . , ' +`. Octa writes names and references in that set: German
umlauts as two letters (`ä` as `ae`, `ß` as `ss`), other accents dropped
(`é` as `e`, `ł` as `l`), `&` as `+`, the euro sign as `EUR`, and anything
else as a space.

## What the file holds

One batch from one account on one date, in euros, as SEPA credit transfers
with shared charges (`SLEV`). The message is named `OCTA-` and the date and
time it was written. A payment without an end-to-end ID gets `NOTPROVIDED`, as
the standard asks. Files of both formats were checked against the official
ISO 20022 schemas.

The account and the format are kept once a file is written, so the next file
starts with them (`sepa_debtor` and `sepa_version` in
[Settings](../reference/settings.md#settings-with-no-dialog-control)).
Nothing else about the payments is kept.

## Limits

- Euro credit transfers only: no direct debits, no instant or urgent payments.
- One execution date per file.
- Octa checks that an IBAN is valid, not that its country is part of SEPA.
- A database tab or a file still loading pays the rows loaded so far, and the
  dialog says so.

## See also

- Command line: [`--sepa`](../cli/sepa.md)
- MCP: [`sepa_transfer`](../mcp/tools/sepa_transfer.md)
