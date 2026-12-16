# `personal_data_map`

Reads the first rows of every table and file in many places and lists the
columns that look like personal data.

Read-only, and kept when the server runs with `--mcp-read-only`.

## Two calls: the plan, then the run

Without `confirm: true` nothing runs. The answer is the plan: what would be
read and how each billed service there charges. Show it to the user, then call
again with `confirm: true`. In the Octa app's Assistant the user is asked in a
window every time.

## Input schema

| Name          | Type    | Meaning                                                             |
|---------------|---------|---------------------------------------------------------------------|
| `databases`   | array   | `{connection, catalog?, schemas?}`, as in `database_overview`       |
| `cloud`       | array   | Cloud folders as `s3://`, `az://` or `gs://` URLs                   |
| `folders`     | array   | Folders on this computer                                            |
| `subfolders`  | boolean | Read the subfolders of every cloud and local folder too             |
| `sample_rows` | integer | Rows per table and file; 0 for every row. Default: Settings (1,000) |
| `confirm`     | boolean | Run it. Absent or false: answer with the plan only                  |
| `limit`       | integer | Rows of each answer table; 0 for all                                |

## Result

`findings` has one row per column: `source`, `location`, `table`, `column`,
`kind`, `matched`, `sampled`, `confidence`, `found_by` (`name`, `values` or
`name and values`). `checked` has one row per table and file: `source`,
`location`, `table`, `status` (`checked`, `failed`, `skipped`), `rows_sampled`,
`note`. `problems` names every place not read in full. `note` says which
kinds are found by their column name only: names, countries and
addresses.

## See also

- In the app: [Personal data map](../../usage/personal-data-map.md)
- Command line: [`--pii-map`](../../cli/pii-map.md)
- One file: [`detect_pii`](detect_pii.md)
