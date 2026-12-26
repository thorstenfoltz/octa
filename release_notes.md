This release is about moving a lot of data. Copies between clouds, exports of
whole databases and loads into a database are faster, cost less and can go on
where they stopped. Damaged files now say that they are damaged, large files
open faster, and every translation was written anew.

Some fixes matter for copies you already made. Everything read from **Oracle**
stopped at 100 rows. **Copy to another connection** and **Export tables** could
repeat or miss rows of a table with more than 50,000 rows, and **Append**
between two PostgreSQL, MySQL, Redshift or YugabyteDB servers put values into
the wrong columns when the two tables list their columns in a different order.
Reading a **REST endpoint** page by page could stop early and call the result
complete. The entries under **Lost or changed data** say what to check.

## What's new

### Big copies between clouds

- **Buckets of one provider copy without your computer in between.** S3 to S3
  on the same service, Google Cloud to Google Cloud and two containers of one
  Azure account (signed in with the account key) copy on the provider's side
  when the sign-in of the destination may read the source.
- **Everything else goes several blocks at once**, as many as **Parallel
  connections** in the cloud connection allows.
- **A copy that stopped goes on.** Run it again and files that are already
  there unchanged are left out. The summary says how many. A move goes on with
  the files still at the source.
- **No limit of 10,000 files** per copy, move or delete any more.
- **S3 files over 5 GB** can be copied inside S3.

### Know what a big copy does before it starts

- **A summary comes first** when a cloud copy or move is over 10 GB, a database
  table has over 10 million rows, or something at the target gets overwritten or
  replaced. It shows the size, the way the data takes and what is lost, and
  waits for **Start now**. Small copies still start with one click. The window
  names the limit, and **Settings > Performance** changes both of them.
- **Progress and a real Stop.** The window shows what is done so far, and
  **Stop** ends the work. Closing the window or quitting Octa stops it too, and
  the status bar says how far it came. After more than a minute of work, Octa
  asks before it stops. Before, **Cancel** closed the window and
  the copy went on unseen.

### Between a database and the cloud

- **Load into database...** on a file in the cloud tree writes it into a table
  without opening it, with no row limit. It takes every format Octa reads.
- **Export tables...** writes straight into a cloud or SFTP folder. Pick the
  connection under **Where**. On the command line, `--out-dir` takes an address
  such as `s3://bucket/exports/`, and so does the MCP tool `export_db_tables`.
- **A large table is read with one query**, not one per 50,000 rows. BigQuery,
  Athena, Snowflake and Databricks bill one query for it.

### Large Parquet files in a cloud library

A query on a Parquet table of 64 MB or more reads only the columns and rows it
needs, in the bucket, instead of downloading the files whole. Two columns of a
5 GB table are two columns over the network. **Settings > SQL > Libraries >
Read Parquet in the bucket from (MB)** changes the size. It works on S3, Azure
and Google Cloud (with an HMAC key pair).

### Damaged files say so

A download that broke off, or a file that changed on a bad disk, used to open
without a word, sometimes as an empty table. Now a banner above the table says
what is wrong, for example that the file ends too early, that rows are missing,
or that its checksums do not match. A file that is too damaged to open is
refused with **This file is damaged or incomplete** and the reason.

The command line prints the same as a warning, the MCP tools return it as
`damage_note`, and **Batch convert** names it per file in its report. A changed
number in a file without checksums, such as a CSV, cannot be noticed by any
program.

### Faster

- **Large CSV and Parquet files** open in about a third of the time.
- **Find near-duplicates** and **Merge duplicate rows into one** are more than
  ten times as fast on 100,000 rows.
- **Report**, **Data drift** and **Data quality report** are three to seven
  times as fast on a million rows.
- **Tables with very many columns** scroll smoothly, and a chart is worked out
  again only when its data, its filter or its settings change.
- **`-f json` on the command line** needs far less memory for a big table.

### My IP address

**Help > My IP address...** shows the IPv4 and IPv6 address servers see you
at, for the firewall list of a database or a bucket. The same button is beside
**Test connection**. Octa asks the service ipify.org for it, only when you open
the window or click **Ask again**.

### Smaller additions

- **Views carry a dimmed "view"** after their name in the database tree and in
  the table picker for SQLite, DuckDB and GeoPackage files, which left views out
  until now. A view from a file opens read-only. `--db-tables` has a new last
  column `kind`, and the MCP tool `list_db_tables` gives views `kind: "view"`.
- **BigQuery: Also show projects** lists public projects such as
  `bigquery-public-data` beside your own.
- **Find a command (Ctrl+K) knows every menu entry** now. More than 30 were
  missing, such as **Move column left**, **Map view** and **Discard all edits**.
  The formats of **Open as** and **Reopen as** have a line each, so
  `open as csv` works. All but those formats can get a key of their own in
  **Settings > Shortcuts**.
- **New models for the assistant**: Claude Opus 5.6 and Sonnet 5.6, GPT-6.3
  Astra, GPT-6.2 Astra and Sol, Gemini Helium and Gemini 4 Neon, Hydrogen and
  Carbon, Mistral 5 Flash and Nano, GLM-5.4 and GLM-5.3 FlashX, and new open
  models through OpenRouter. Models their provider has ended or will end soon
  leave the list, and names you typed yourself stay. A new installation starts
  Gemini with Helium.
- **A cohort table asks before it gets huge.** One made-up date such as
  `9999-12-31` makes millions of columns. Octa names the first and the last date
  and the number of columns, and you choose **Make it anyway** or **Cancel**. A
  table that does not fit into the free memory is not made. Before, Octa made it
  without asking, and the window hardly responded. A heatmap with more columns
  or rows than **Chart max categories** allows is left out.
- **VAT numbers of 13 more countries** are checked by their check digit and not
  only by their shape, among them Spain, Greece, Ireland and the Czech Republic.
- **The MCP setup page** covers OpenAI Codex and GitHub Copilot, and shows how
  to run a smaller or read-only Octa next to the full one.

## What behaves differently

- **A folder move deletes each file as soon as its copy has arrived.** When it
  stops partway, some files are at the destination and the rest still at the
  source, each of them whole. Run it again to move the rest. Before, the source
  stayed complete until the very end.
- **A move or copy whose files would land on one another is refused**, such as
  moving `a/` to the top of its bucket when it holds both `a/x` and `a/a/x`.
- **BigQuery: Database is your own project now**, the one that pays for the
  queries. The field **Billing project** is gone. Saved connections are changed
  over when Octa starts, and `billing_project=` still works on the command line.
- **Append matches columns by name** in every copy. A source column the target
  does not have is refused.
- **Copying an empty table makes it at the target**, with its columns and no
  rows. Before, **Create new** and **Replace** reported success and did nothing,
  except between PostgreSQL, MySQL, Redshift and YugabyteDB. An empty
  collection of a document store has no columns, so there the copy says so.
- **Months between two dates count the time of day.** 15 January 18:00 to
  15 February 06:00 is 0 months, twelve hours short of one. Swapping the two
  dates gives the same number with a minus.
- **Equals compares numbers by their value** in filters, colour rules and
  conditional columns, so `equals 1000` finds `1000.0`. A number with a zero in
  front stays a code: 7 does not find `007`.
- **An empty cell is neither less nor greater than anything**, as in SQL. A
  filter, colour rule or conditional column with `amount < 100` leaves rows
  without an amount out. Before, it matched them. This also holds for the colour
  rules saved into an Excel file, where Excel takes an empty cell for 0.
- **A formula is read as a whole or not at all.** Before, Octa left out what it
  could not read and showed the result of the rest. `1e6` counted as 1. It works
  now, and so does a minus in front, such as `-A1`.
- **An MCP tool refuses an argument it does not have** and names it. Before, a
  misspelt argument was ignored and the call reported success.
- **Harmonise schemas and Union tables refuse a table with both `ID` and `id`**
  when capitals are ignored. Before, one of the two was lost without a word.
- **A validation rule that cannot run counts as failed**, in `octa --check` and
  in the MCP tool `check_rules`. That is a rule with a broken pattern, an
  unknown kind or a missing setting. Before, it counted as passed, so a check
  that is green today can turn red. A rules file with a misspelt word, or
  without any rule, is refused.
- **A misspelt word in an anonymise spec or a recipe is refused** and named.
  Before, it was ignored, and `"slat"` instead of `"salt"` gave hashes without a
  salt.
- **Hive folders are named the way Spark, DuckDB and pandas do it.** `a/b`
  becomes `a%2Fb`, and a missing value goes into `__HIVE_DEFAULT_PARTITION__`,
  so all of them read the values back exactly. Folders written earlier keep
  their names.
- **A start or end that is not a date is no longer passed over** when Octa looks
  for overlaps. `octa --overlaps` exits with 1, the MCP tool lists the rows, and
  the Timeline says how many it does not draw.
- **Seasonality gives no percentage for fewer than three full seasons.** Two
  seasons always match their own average, so it said about 100 percent even for
  pure chance.
- **Detect PII needs more than digits for a phone number.** It has to be written
  like one, or the header has to say phone. Before, revenue, coordinates,
  barcodes and order numbers were reported.

## Fixes

### Freezes and crashes

- **Opening the SQL panel with three or more tabs open** froze Octa, in most
  cases for good. Pressing **Run** while the other tabs were still being copied
  did so too.
- **Compare froze on big files.** With two Parquet files of 20 MB the
  window stood still for seconds at every click. They are compared once now,
  with a progress bar, and the second file is read in the background.
- **Sorting a column with numbers and words in it**, as JSON files often have,
  closed Octa. So could a column with `NaN`.
- **Damaged files** could close Octa or stop it responding. This concerned
  NetCDF, SAS transport, MATLAB, ORC, Outlook `.olm`, GeoJSON, Parquet, Arrow
  and Stata. They open as far as they can be read now, or give an error message.
- **Convert units and Clean-up suggestions** crashed on some text in other
  alphabets and on signs such as `€`. Amounts like `4,00 €` are split into
  number and currency now.
- **Generate test data** crashed when the only filled cell of a number column
  holds no number.

### Lost or changed data

- **Oracle results stopped at 100 rows** without a word, in a table's tab, the
  SQL panel, an export and a copy. They are read whole now. If you exported or
  copied an Oracle table with more than 100 rows, do it again.
- **Rows could come twice or go missing** when a table of more than 50,000 rows
  was exported or copied. Octa asked for it in steps, and a server may order
  the rows differently each time. If you exported such a table, or copied it
  between other engines than PostgreSQL, MySQL, Redshift and YugabyteDB, do it
  again.
- **Append put values into the wrong columns** when source and target list
  their columns in a different order. This happened between PostgreSQL, MySQL,
  Redshift and YugabyteDB. If you appended to such a table, check it.
- **REST endpoints with offset and limit lost rows** when the server sends
  fewer rows per page than asked for. Octa took the first short page for the
  last one. If you saved data from such an endpoint, read it again.
- **Undo after a save could change the wrong row.** This happened after you
  deleted a row, saved, and then took the deletion back, in a database table and
  in a workbook. The row comes back as a new one now, and the next save adds it.
- **An edit in a DuckDB table changed other cells of the same row** when the
  table is open through a saved connection and has a `TIMETZ` or `BIT` column.
  `10:00:00+05` became `10:00:00+01`. With a `BIGNUM` column the save failed. If
  you edited such a table, check it. All three types show their real value now.
- **Settings and saved connections were lost** when `settings.toml` was saved by
  an editor in another character set than UTF-8. Octa started with the defaults
  and wrote them over the file. It reads such a file now. When one of its own
  files cannot be read at all, a copy goes into the `backups` folder first.
- **The hour that comes twice in autumn** was saved in UTC to ORC, ODS, Stata
  and SPSS files, so 02:00 became 00:00 or 01:00. The other rows were right.
  **Data quality report** showed a gap there, and Seasonality left those rows
  out.
- **Dates before March 1900 were a day off** when saved into an existing Excel
  workbook, and `1899-12-31` came back as `00:00:00`.
- **Typing could change a cell you did not see.** The arrow keys stepped onto
  hidden columns. They skip them now.
- **A formula in Insert Column used the wrong columns** when the new column
  went in front of the ones it names. If you added a column that way, check it.
- **Rows inserted as one block came in reverse order** through the MCP tool
  `edit_table`.
- **ABC class put a row one class too high** when its share is exactly on a
  limit, such as 95 percent.
- **A script in `BEGIN ... END` was reported as done and never ran** on
  BigQuery, Snowflake, Databricks, Athena, Trino, ClickHouse and Exasol. It is
  sent to the server now.
- **Fill series wrote wrong numbers** past 16 digits, cut off fractions of a
  second, and refused a start in the hour that comes twice in autumn.
- **A file could be deleted without being copied** when it arrived in a cloud
  folder while that folder was being moved. It stays where it is now.
- **A copy between two Azure accounts or two S3 services** stayed inside the
  source when both containers or buckets have the same name. It goes to the
  destination now.
- **Moving several cloud files with the same name into one folder** kept only
  the last and deleted the others at the source. The later ones now get a
  number, such as `report_2.csv`.
- **Moving a cloud file onto itself through two connections** to the same place
  deleted it. It now stays, and so does a file that changes during the move.
- **Replacing a database table with itself through two connections** to the same
  database deleted it. The copy is refused now.
- **Split into files lost rows** when two values led to the same file name, such
  as `a/b` and `a_b` in the folder layouts, or `x`, `x` and `x_2` as flat files.
  **Batch convert** had the same problem with `x_2`.
- **Split into files stopped halfway** at a very long value, with some of the
  files already written. The name is cut now, and the value in the file stays
  whole. On Windows a value ending in a space stopped it too when each value got
  its own folder.

### Cloud storage

- **A move deleted at a connection without Allow writes.** It needs the
  permission on both sides now.
- **File names with letters such as `Ü` or `é`** were uploaded as
  `%C3%9Cbersicht.csv`, and files that had such names could not be opened. Names
  stay as they are now. Files uploaded before keep the odd name until you upload
  them again.
- **Copying a folder to SFTP or WebDAV** could fail when several files needed
  the same new folder at once.
- **An upload that broke off** left its parts in the bucket, where the provider
  may charge for them. They are removed now.

### Databases

- **Views were missing** from the tree on SQL Server, Snowflake and Exasol, and
  materialised views on PostgreSQL.
- **A DuckDB file whose only table is in another schema than `main`** did not
  open. Octa said the table has no columns.
- **Athena listed 50 tables** of a schema and no more, and Cosmos DB only the
  first page of its databases and containers. All are listed now.
- **An IPv6 address as host** did not work for SFTP, ClickHouse, Elasticsearch,
  OpenSearch, Trino, Cassandra and REST connections.
- **Writing a large table to Oracle** failed after about 300 statements. Copies,
  **Load into database**, **Create new** and **Replace** go through now. One
  very large **Append** of an open table is still refused, and writes nothing.
- **An empty Exasol table** opened without its columns.
- **Octa crashed on a statement with a quoted name such as `"über"`** on
  BigQuery, ClickHouse, Databricks and Snowflake.

### REST endpoints

- **Cancel in the status bar** stops a running read. A tab you were refreshing
  keeps its rows.
- **A server that asks to slow down** (HTTP 429) is asked again after the time
  it names. Before, the read failed.
- **A 404 after the last page** ends the read and keeps the rows.
- **Only the first page was read** when the address of the next one holds a
  comma or the server sends two `Link` headers. An address without the host name
  ended in an error.
- **Rows inside a wrapper are found** without a records path. Before, the result
  was one very wide row.
- **A server that ignores the page number** was asked for the same page up to
  10,000 times. The read ends at the first repeat.

### Files and formats

- **A `.json` file with one object per line** opens now, and is saved the same
  way.
- **One damaged character in a JSON, XML or text file** turned every `ä`, `é`
  and the like in it into two wrong characters.
- **SAS dates and times with fractions of a second** showed as a number such as
  `1772409599.123456`.
- **A Stata file with very large numbers** could not be opened again after
  saving.
- **A workbook was not written** when the name of a sheet starts or ends with an
  apostrophe, or is `History`, which Excel keeps for itself. The name is
  adjusted now.
- **A GeoJSON file with an empty point** was refused as a whole.
- **Calendar events with a duration** instead of an end had no end time, and
  some spellings of a mail's date were not read.
- **A tag left open while editing XML as text** went into the table without a
  word. You stay in the text now and see the error.
- **History of a file in Git LFS** showed the pointer text instead of the file.

### Tables and menus

- **Jumping to a cell** ended in the wrong place when columns are hidden, and
  could put the cell under the frozen columns. **Replace next** never scrolled
  sideways.
- **The view jumped with cell line breaks on**, after an edit or a new column
  width. It keeps its top row now, and long text in a hidden column no longer
  makes a row tall.
- **Find a command greyed the wrong entries.** Open table folder, File internals
  and Apply recipe could not be run there although their menus allowed it, nor
  could Save as for a text file. Others, such as Undo with nothing to undo,
  looked usable and did nothing.
- **View > Table view on a chart tab** replaced the chart, with no way back to
  it. The entry is greyed there now.
- **The hover of Show hidden columns** said that no column is hidden, also when
  some were.
- **A shortcut tapped quickly was lost** while a big table was drawing.
- **The filter list under a column header names empty cells** and counts them.
  They were missing there, so unticking any value also hid the rows with an
  empty cell.

### Analysis and calculation

- **Summary failed on a date such as `9999-12-31`**, and after text was typed
  into a column of dates or numbers. The MCP tool `profile` failed too.
- **Timestamps before 1677 or after 2262** were not read as times in charts,
  **Funnel** and **Customer segments (RFM)**.
- **The Sum row in Summary** showed `summary_stat.sum` instead of its name.
- **Formulas and percentages** calculate with the digits you see. `0.1 + 0.2` is
  0.3, not 0.30000000000000004.
- **Seasonality and Forecast went wrong over one missing month or day.** Every
  point after the gap counted for the wrong part of the season.
- **A column that holds the same decimal number in every row** showed
  correlations that do not exist, and all its values counted as outliers.
- **Detect PII** took an IBAN written with spaces for a credit card.
- **Compare distributions** said "0% lower" when only the spread differs. It
  names the spread now.
- **The Benford check** misread the first digit of a few small numbers. 0.0003
  counted as a 2.
- **Date/Time calculation** turned `NaN` into 1970-01-01, and a difference under
  a millisecond into 0.
- **Copy as IN list** gave SQL that does not run when the column holds `NaN`.
- **Charts leave out `NaN` and infinity.** Before, a histogram counted `NaN` in
  its first bar, and one infinite value squeezed everything into a single bar.
- **Generate test data** took some columns of repeating numbers for unique.
- **Two columns could end up with one name** after trimming or cleaning headers.
  The second gets a number, such as `id_2`.
- **Extract pattern** filled in the whole match when the group in the pattern
  matched nothing. The cell stays empty now.
- **Data validation:** `NaN` passed an **In range** rule, and two long numbers
  that differ in the last digit counted as equal.
- **Clean-up suggestions** said a table is clean when the scan was cancelled.

### Assistant

- **Gemini failed when a question needed your data.** Gemini 3 and newer want a
  signature back with every tool result, and Octa did not send it.
- **The token counter for Gemini** counted the question again with every piece
  of the answer, and left out the thinking.
- **The assistant says so when it stops** at its limit of tool rounds. After
  **Cancel** it still knows which steps were finished.

### Translations

- **All 34 translations were rewritten** in the words people use in that
  language, not word for word from English.
- **Some texts were wrong in every language**, English included. The hint of
  **Compare rows...** had yes and no the wrong way round, and the hints of
  secret fields did not say that Octa keeps a secret in `settings.toml`, as
  plain text, when the system has no keyring.
