# Pseudonymise Columns

**Data > Pseudonymise...** swaps the values of the columns you tick for codes
such as `TDZAFJ-04817`, and writes a **key file** that knows which code stands
for which value. Send the table away, get it back with results in it, and
**Data > Put real values back...** turns the codes into names again.

That way back is the difference from
[Anonymise Columns](anonymize-columns.md), which scrambles values for good.

## Make the codes

1. Tick the columns. They all share one key, so somebody who appears under both
   `sender` and `receiver` gets the same code in both. Empty cells stay empty.
2. Choose where the key file goes. Octa suggests `<your file>-key.csv.zip`.
3. Type a passphrase twice. Tick **Remember** to keep it in this computer's
   keyring, or in `settings.toml` as plain text when there is none.
4. Change the code prefix if you like. It is `TDZAFJ` unless you type another.
5. Press **Pseudonymise**.

The key file is written first. If that fails, the table is left as it was, so
there are never codes without a key. Ctrl+Z takes the whole step back.

The codes are numbered in random order, not in the order of the rows, so a code
says nothing about where its value stood. They have at least five digits. A
column of numbers becomes a text column, because codes are text.

!!! warning "Save the table under a new name"
    The codes are in the open tab. The file on disk still holds the real values
    until you save. Use **File > Save as...** for the copy you send away, and
    keep the key file out of that mail.

[Detect PII](detect-pii.md) has a **Send to Pseudonymise** button that opens the
dialog with the columns it found already ticked.

## The key file

The key file is a zip protected with AES-256 that holds one table, `key.csv`,
with the columns `code` and `value`. Octa, 7-Zip and Keka open it. The zip tools
built into Windows and macOS do not.

Whoever has the key file and its passphrase can read every real value. Whoever
has lost either one cannot get them back, and neither can Octa.

## Add to an existing key

Tick **Add to an existing key** when next month's file should use the same
codes. Values the key already knows keep their code. New values get new codes,
a number is never used twice, and the key file is updated. The key keeps the
prefix it was made with.

Without that tick Octa never writes over a key file that is already there,
because everything it coded could then not be turned back.

## Put the real values back

1. Open the table that holds the codes and pick **Data > Put real values
   back...**.
2. Choose the key file, type its passphrase and press **Open key**. Octa ticks
   the columns that hold codes from this key.
3. Press **Put real values back**.

A cell that holds no code from this key stays as it is, and the status bar says
how many there were. Values come back as the text they were, so a postcode
`01234` keeps its zero.

## Good to know

- On a table that is only partly loaded, the codes cover the loaded rows. Load
  the rest first.
- Pseudonymise is not recorded in a [recipe](recipes.md), because it needs a
  passphrase.

## See also

- Command line: [`--pseudonymize`](../cli/pseudonymize.md) and
  `--restore-values`
- MCP and the assistant: [`pseudonymize`](../mcp/tools/pseudonymize.md) and
  [`restore_values`](../mcp/tools/restore_values.md)
