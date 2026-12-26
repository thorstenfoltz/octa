# Damaged files

A download that broke off, a disk with a bad spot or a copy that ran out of
space leaves a file that is not all there. Octa opens what it can still read
and says so in a banner over the table, so nobody takes half a file for the
whole one. Read the message before you save over the file: what is missing
from the table is missing from the saved file too.

A file too damaged to open is refused with **This file is damaged or
incomplete**, followed by what the reader stumbled over.

## What the banner says

| Message                                            | What happened                                                                                                                                                 |
|----------------------------------------------------|---------------------------------------------------------------------------------------------------------------------------------------------------------------|
| This file ends too early                           | The file stops before its own end: a table, tag, message or statement still open, a database smaller than it says it is                                       |
| This file says it holds 500 rows, but only 320 ... | The file states its number of rows (Parquet, ORC, SPSS) and fewer could be read                                                                               |
| Some entries in this file (3) are damaged          | Messages, contacts or other entries of a mail file that could not be read. The others are there                                                               |
| Its checksums do not match its contents            | The file carries checksums, and at least one says that its contents changed since it was written. Do not trust the values                                     |
| Some characters in this file are damaged           | Bytes that are no text in the middle of a UTF-8 file. They show as the replacement character, a question mark in a diamond                                    |
| A quotation mark in line 120 is never closed       | Everything after that quotation mark became one value, as in Excel. Open the [Raw view](view-modes/raw-text.md), go to that line and close or delete the mark |
| The last row has fewer values than the others      | A CSV that ends in the middle of a row, without a line break. Often a download that stopped early                                                             |

## What Octa can notice in which format

| Format                                   | A missing end                                        | Changed contents            |
|------------------------------------------|------------------------------------------------------|-----------------------------|
| Excel `.xlsx`, `.xlsm`, `.xlsb`          | Refused                                              | Yes, by its checksums       |
| Parquet                                  | Refused                                              | When written with checksums |
| ORC, SPSS                                | Refused, or the rows that are missing                | Rarely                      |
| SQLite, GeoPackage                       | Yes, or refused                                      | Rarely                      |
| CSV, TSV                                 | An open quotation mark or a last row that is shorter | Only damaged characters     |
| JSON                                     | Refused                                              | Only damaged characters     |
| XML, HTML                                | Yes                                                  | Only damaged characters     |
| SQL dumps                                | Yes                                                  | No                          |
| Mail, calendar and contact files         | Yes, but for a mail of nothing but text              | Entries that cannot be read |
| SAS transport, TAR                       | Yes                                                  | No                          |
| Text, YAML, TOML, fixed-width, log files | No                                                   | Only damaged characters     |

**A file without checksums cannot give away a changed value.** When a bit
flips in a CSV and a 1 becomes a 3, the 3 looks like any other number, to Octa
and to every other program. The same goes for a CSV cut exactly between two
rows. If a file matters, compare it with the original, for example with
[Compare folders](compare-folders.md), which compares files byte by byte.

A CSV with more rows than the initial-load limit is not checked at its end,
because the end is not read yet.

## On the command line and through MCP

The command line prints the same sentences as a `warning:` on stderr, so a
pipe stays clean:

```
$ octa --head orders.csv
warning: orders.csv: The last row has fewer values than the others and no line break after it. The file may be cut short.
```

The MCP tools return them as `damage_note` beside the answer.
[Batch convert](batch-convert.md) names the damage per file in its report, and
a search or a map over many files lists a damaged file among those that were
only read in part.

## See also

- Command line: [`--head`](../cli/head.md), [`--batch-convert`](../cli/batch-convert.md)
- MCP: [`read_table`](../mcp/tools/read_table.md), [`batch_convert`](../mcp/tools/batch_convert.md)
- [Password-protected files](protected-files.md), which are locked and not damaged
- [Supported formats](../getting-started/supported-formats.md)
