# `--partition-by`

Split a file into one output file per distinct value of a column, written
into a directory. The input file is never modified.

```
octa --partition-by COL --out-dir DIR FILE [--partition-format EXT]
```

`--out-dir` is required (created if absent). `--partition-format` sets the
output extension without the dot (e.g. `csv`, `parquet`); it defaults to the
source file's extension.

## How it works

Octa writes one file per distinct value of `COL`, named after the value.
Partitioning a sales table by `region` produces `north.csv`, `south.csv`,
and so on. A one-line summary is printed to stderr.

## Examples

```
octa --partition-by region --out-dir ./by_region sales.csv
octa --partition-by year --out-dir ./by_year sales.parquet --partition-format parquet
```

## Split into parts

`--split-rows N` and `--split-size SIZE` cap what one file holds. They work
alone (the whole table is cut into numbered parts) or with `--partition-by`
(each group is cut):

```
octa --split-rows 100000 --out-dir ./parts sales.csv
octa --split-size 25MB --out-dir ./parts sales.csv
octa --partition-by city --partition-layout hive-parts --split-rows 50000 --out-dir ./by_city sales.csv
```

| Option              | Meaning                                                                |
|---------------------|------------------------------------------------------------------------|
| `--split-rows N`    | At most N rows per file                                                |
| `--split-size SIZE` | At most SIZE per file: `25MB`, `500KB`, `1GB` (1 MB = 1,000,000 bytes) |

Sizes also take `MiB`, `GiB` (1 MiB = 1,048,576 bytes). Files land a little
under the limit, not packed to the byte.

Once a limit is set every file is numbered: `sales_part_0001.csv` without a
column, `part-0001.csv` counted per folder with `folder` and `hive-parts`,
and Hive's `data.csv` becomes numbered parts too. (Folder and hive-parts
layouts now count `part-0001` per folder, not across the whole run.)

The split reads every row of the source; `--rows N` caps it on purpose.

## One Excel workbook, a sheet per value

`--partition-workbook OUT.xlsx` writes ONE workbook instead of a folder of
files, with a sheet for every value of the `--partition-by` column:

```
octa --partition-by region --partition-workbook by_region.xlsx sales.csv
octa --partition-by region --partition-workbook by_region.xlsx --split-rows 100000 sales.csv
```

stdout lists `sheet<TAB>rows`, one line per sheet, with no header; a
summary goes to stderr. `--split-rows` counts per sheet: a group with more
rows, or more than Excel's 1,048,575 rows, continues on a sheet named like
the first plus `(2)`, then `(3)`. Sheet names follow Excel's rules: the
characters `[`, `]`, `:`, `*`, `?`, `/` and backslash become `_`, names are
cut to 31 characters, names that differ only in case are numbered (Excel
treats `Berlin` and `BERLIN` as one sheet), and an empty or missing value is
`(empty)`.

It is refused, with a message saying why, when:

- `--partition-by` is missing (the sheets are its values);
- `--out-dir`, `--partition-format` or `--partition-layout` is given (the
  one file is named by `OUT.xlsx`);
- `--split-size` is given (there is one file, so no size per file);
- `OUT` does not end in `.xlsx`.

## See also

- In the app: [Split into files](../usage/partition-by-column.md), including
  **All in one Excel workbook**.
- The [`partition_table`](../mcp/tools/partition_table.md) MCP tool
  (`one_workbook: true`).

## Layouts

`--partition-layout` takes four words. With `city` holding `New York`,
`Berlin` and `Sao Paulo`:

```bash
octa --partition-by city --out-dir ./by-city --partition-layout hive sales.csv
```

| Word             | On disk                                                    |
|------------------|------------------------------------------------------------|
| `flat` (default) | `new_york.csv`, `berlin.csv`, `sao_paulo.csv`              |
| `folder`         | `New York/part-0001.csv`, `Berlin/part-0001.csv`           |
| `hive`           | `city=New York/data.csv`, `city=Berlin/data.csv`           |
| `hive-parts`     | `city=New York/part-0001.csv`, `city=Berlin/part-0001.csv` |

**All four hold the same rows**, and all four can be reopened as one table
with **File > Open table folder...**, because the partition column is written
into every file whichever you pick. Only the names differ - and only `flat`
loses information in them: it folds the value to lower case and turns
anything that is not a letter or digit into an underscore, so `New York`,
`new-york` and `NEW_YORK` all become `new_york`, with `_2` and `_3` appended
to disambiguate. Letters of every alphabet stay: `Москва` becomes
`москва.csv`. `folder` keeps the value as it is, turns only characters that
cannot appear in a path into `_`, and leaves out dots and spaces at the end.

`hive` is what Spark, Athena, DuckDB and pandas expect from a partitioned
dataset; the `-parts` variants use the `part-0001` file naming those tools
write themselves. Both write special characters as those tools do, `a/b` as
`a%2Fb`, so the value is read back exactly, and put missing values into
`__HIVE_DEFAULT_PARTITION__`.

A very long value is cut in the name, because a file system takes 255 bytes at
most. The value inside the file stays whole.
