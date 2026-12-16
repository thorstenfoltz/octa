# `--pii-map`

```bash
octa --pii-map [--in-db CONNECTION[/SCHEMA]] [--in-cloud URL] [--in-folder PATH] \
     [--pii-sample N] [--recursive] [--yes] [-f tsv|json|csv]
```

Reads the first rows of every table and file in the places named and lists
the columns that look like personal data. Emails, phone numbers, IP
addresses, card numbers, IBANs, social security numbers, birth dates,
postcodes and gender are found by their name or their values; names,
countries and addresses by their column name only.

How many rows: `--pii-sample N`, else the **Personal data map: rows per
table** row in Settings (1,000 unless you changed it). First rows, not a
spread across the table: a spread would read the whole table on most
databases.

Before anything runs, Octa prints on stderr what it will read and how each
billed service there charges, then asks `Start? [y/N]`. `--yes` answers for
you. In a script with no terminal and no `--yes`, nothing runs and the exit
code is 1.

## Output

One row per column found:

| Column       | Meaning                                                  |
|--------------|----------------------------------------------------------|
| `source`     | The connection or folder                                 |
| `location`   | The schema, or the file's path inside the folder         |
| `table`      | The table, or the table inside a file that holds several |
| `column`     | The column                                               |
| `kind`       | `email`, `phone`, `iban`, `credit_card`, ...             |
| `matched`    | Sampled values that look like that kind                  |
| `sampled`    | Values looked at                                         |
| `confidence` | 0 to 1                                                   |
| `found_by`   | `name`, `values`, or `name and values`                   |

A place that could not be read is named in a `warning:` on stderr. The app
shows the full list of places checked in a second tab.

## Examples

```bash
octa --pii-map --in-db crm --yes
octa --pii-map --in-db warehouse/SALES --in-cloud s3://data-lake/raw/ --recursive --pii-sample 5000 -f csv
```

## See also

- In the app: [Personal data map](../usage/personal-data-map.md)
- MCP: [`personal_data_map`](../mcp/tools/personal_data_map.md)
- One file: [`--detect-pii`](pii.md)
