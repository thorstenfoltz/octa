# Personal data map

Which columns hold personal data, across every database, bucket and folder
you pick. Octa reads the first rows of every table and file there and lists
each column whose name or values look like emails, phone numbers, IP
addresses, card numbers, IBANs, social security numbers, birth dates,
postcodes or gender, or whose name says it holds names, countries or
addresses.

Open it from **Analyse -> Personal data map...**. No table needs to be open.

## Where to look

The window is the one [Multi-search](search-and-filter.md#searching-chosen-places)
uses: tick saved database connections (whole, or schema by schema), cloud
folders (with **Include subfolders**) and folders on this computer
(**Add folder...**).

## How many rows

The first 1,000 rows of every table and file, or what you set under
**Settings -> Performance -> Personal data map: rows per table** (tick
**Unlimited** for every row). First rows, not a spread across the table: a
spread would read the whole table on most databases. More rows find more,
take longer and cost more on services that bill by the data read.

## Before running

**Next** lists what the map will read: tables per connection, files and bytes
to download per folder, and how each billed service there charges. Nothing
runs until you press **Start**, every time.

## The result

Two tabs, **Personal data** in front:

| Column       | Meaning                                                  |
|--------------|----------------------------------------------------------|
| `source`     | The connection or folder                                 |
| `location`   | The schema, or the file's path inside the folder         |
| `table`      | The table, or the table inside a file that holds several |
| `column`     | The column                                               |
| `kind`       | What it looks like: `email`, `phone`, `iban`, ...        |
| `matched`    | Sampled values that look like that kind                  |
| `sampled`    | Values looked at                                         |
| `confidence` | 0 to 1                                                   |
| `found_by`   | `name`, `values`, or `name and values`                   |

**Checked places** lists every table and file with `status` (`checked`,
`failed` or `skipped`), the rows read, and the reason when it was not read.
The note above both tabs says which kinds are found by their column name
only, and names everything that was not read in full.

Both tabs are ordinary tables: sort, filter, save or copy them like any
other.

## See also

- One table at a time: [Detect PII](detect-pii.md)
- Command line: [`--pii-map`](../cli/pii-map.md)
- MCP: [`personal_data_map`](../mcp/tools/personal_data_map.md)
- Settings: [Personal data map: rows per table](../reference/settings.md#performance)
