Octa now talks to **ten more databases**, MongoDB, Cassandra, SAP HANA,
Elasticsearch and DynamoDB among them, and can update the rows a database
already has without touching the rest. **Save on an Excel workbook** writes
only the cells you changed and keeps the other sheets, formulas and charts.
Octa reads tables from **scans, pictures, Word and Writer documents and
e-invoices**, searches whole databases and buckets for a value, and swaps
names for codes you can turn back later.

One fix matters for files you already have. Up to 0.22.2, converting or
saving to Parquet or Arrow could leave date and time columns empty. The
first entry under **Fixes** says which files to convert again.

## What's new

### Ten more databases

**CockroachDB**, **YugabyteDB**, **SAP HANA**, **MongoDB**, **Apache
Cassandra**, **Elasticsearch**, **OpenSearch**, **Amazon DynamoDB**, **Azure
Cosmos DB** and **Google Firestore** join the list under **Settings >
Databases**, which makes twenty-two engines. Every driver is built in, so
there is no client to install.

- **Each in its own language.** With **Run on** set to MongoDB, the SQL
  editor takes `db.orders.find({ status: "A" })` as `mongosh` does, and
  Format, Ask, Explain and autocomplete work on it. Elasticsearch and
  OpenSearch take requests as Kibana's Dev Tools writes them, or their SQL.
  Cassandra takes CQL, DynamoDB PartiQL, Cosmos DB its own query language.
  Firestore has none, so query it through a library.
- **Documents open as documents.** A MongoDB collection or an index opens in
  the JSON view, and **View > Table** shows one column per field.
- **Reading and writing.** CockroachDB, YugabyteDB and SAP HANA tables are
  edited like PostgreSQL's. Tabs of the other seven are read-only, and
  **Save to database** writes into them.
- A new page, **Which engine for my service**, lists managed services such as
  Aurora, MongoDB Atlas and Amazon Keyspaces with what to fill in, and says
  which have been tried. SAP HANA was tested on HANA Express, and DynamoDB,
  Cosmos DB and Firestore on their local emulators, not yet in the cloud.

### Update matching rows in a database

**Save to database**, **Write result to DB** and **Copy to another
connection** have a fourth mode, **Update matching rows**. Tick the columns
that name a row, and Octa changes the rows that are there, adds the others
and leaves everything else alone. Before it writes, it shows how many rows are
changed, new and unchanged. It writes nothing when a key is empty or not
unique. ClickHouse cannot change single rows, so the mode is greyed there.

### Excel

- **Save writes into the workbook.** Only the cells you changed are written,
  into the sheet they came from. Other sheets, formulas, charts, formats and
  macros stay, in `.xlsx` and `.xlsm`. Before, Save replaced the file with the
  open sheet alone. When you deleted rows or added columns, Octa asks whether
  to save a new file or replace the whole workbook. Auto-save never replaces
  one. An `.ods` with several sheets asks too.
- **Hidden rows, columns and sheets** open as Excel shows them, with a note
  saying what is hidden. A merged cell over several rows repeats its value in
  each of them.
- **Several tables on one sheet.** Octa finds them and offers to open each in
  a tab of its own.
- **Real Excel pivot tables.** **Save as Excel pivot...** in the Pivot dialog
  writes your data with a pivot table on top that can be rearranged in Excel.
- **Split into one workbook.** Split into files can write a single workbook
  with a sheet per value.

### Scans, pictures, documents and invoices

- **Text recognition** reads tables from scanned PDF pages and from PNG, JPEG,
  WebP and TIFF pictures. It runs on your computer. Octa asks once before it
  downloads the two models, about 12 MB. They know the English alphabet only,
  so `ä` comes out as `a`, and figures need a check afterwards.
- **Word and Writer.** Every table in a `.docx`, `.docm` or `.odt` file opens
  as a table, named after its caption.
- **E-invoices.** XRechnung, ZUGFeRD 2 and Factur-X open as an **Invoice**
  table and an **Invoice lines** table, with exact amounts.

### Looking across many places

Tick databases, buckets and folders, see what a run will read and how each
service bills for it, and press **Start**. Nothing runs before that.

- **Multi-search > Chosen places...** finds a value in every table and file
  there. Databases do the searching on their own server where they can.
- **Analyse > Personal data map...** lists every column that looks like
  emails, phone numbers, IBANs, names and the like, from a sample of each
  table.
- **Analyse > Database overview...** lists every table with its rows, size and
  last change, and every column with its type, read from the catalogue and
  never from the tables.

### Pseudonymise, and back again

**Data > Pseudonymise...** swaps the values of the columns you tick for codes
such as `TDZAFJ-04817` and writes a key file, encrypted with your passphrase.
Send the table away, and when it comes back, **Data > Put real values
back...** restores them. Next month's file can use the same key.

### Rows behind a number

Right-click a figure in a pivot, summary, cohort, funnel or RFM result and
choose **Show rows behind this number**. Octa goes back to the table and
filters it to exactly those rows.

### Working with a table

- **Merge duplicates.** Find duplicates and Find near-duplicates can turn each
  group into one row, with a rule per column such as first filled, newest,
  sum or all values.
- **Convert units.** **Columns > Convert units...** turns kilograms into
  pounds or Fahrenheit into Celsius, also when each cell names its own unit.
- **Sort by your own order**, such as Low, Medium, High, or weekdays and
  months, with **Custom order** in **Sort by columns...**.
- **Dates keep their time zone.** A column converted from text such as
  `2026-07-01 09:35 +02:00` says so in its type. When zones are mixed, Octa
  asks how to read the values without one and can keep each value's zone in a
  column of its own.
- **SEPA transfer file.** **File > SEPA transfer file...** turns rows into the
  XML file online banking imports. Every IBAN, BIC and amount is checked
  first.

### Saving text files

- **Character sets.** A CSV, TSV, text or fixed-width file can be saved in
  Windows-1252, UTF-16, Shift_JIS and others, and a file that came in one is
  saved in it again. Letters that do not fit are listed before anything is
  written. **View > Reopen as > Character set** corrects a wrong guess.
- **Fixed-width files** can be written, with a width per column and a preview.
- **Formats have names.** Save as says "Excel workbook" and "Parquet, for data
  tools" instead of bare endings, with everyday formats first.

### Cloud and connections

- **Hugging Face datasets** can be browsed and opened like a bucket, with a
  saved connection or an address such as `hf://datasets/nyu-mll/glue`.
- **Earlier versions in the cloud.** Where S3, Azure or Google Cloud keeps
  versions of a file, **Earlier versions...** opens, compares or restores one.
- **BigQuery billing project.** Public datasets such as
  `bigquery-public-data` can be queried, with your own project paying.
- **Hide** on a connection or library takes it out of the side list, and
  nowhere else.

### SQL editor and Compare

- **Colours and marked mistakes.** The editor colours your query and
  underlines a mistake such as two commas in a row while you write.
- **History** shows when each query ran.
- **Compare names its sides.** Changed rows carry the names of the two tabs
  instead of `changed_a` and `changed_b`, and **Open as table...** puts the
  whole result into a tab.

### Smaller things

- **Add as library...** is on a tab's right-click menu.
- A large JSON tree scrolls smoothly.
- Typing a database's name into Find a command (Ctrl+K) leads to its form.
- `samples/servers` starts a test server for every engine that runs in Docker.

### Command line and MCP

- **New on the command line:** `--search`, `--pii-map`, `--db-overview`,
  `--pseudonymize`, `--restore-values`, `--convert-units`, `--sepa` and
  `--download-ocr-models`. Existing actions gained `--db-write-mode update`,
  `--dedupe-merge`, `--encoding`, `--fwf-widths`, `--pivot-on`,
  `--partition-workbook` and `--versions`.
- **Seven new MCP tools**, which the assistant has too: `search_sources`,
  `personal_data_map`, `database_overview`, `pseudonymize`, `restore_values`,
  `convert_units` and `sepa_transfer`.

### New settings

- **Mark problems** under **Settings > SQL > Editor** (on).
- **Personal data map: rows per table** under **Performance** (1,000).
- **Word and Writer tables to auto-open** under **Opening files** (5).
- **Text recognition (OCR)** under **Online data**, to download or delete the
  models.
- **Character set** under **Saving files > Write options**, in place of the
  byte order mark box.

## What behaves differently

- **The settings folder is tidied.** Octa moves its files into subfolders the
  first time it starts. Nothing is lost and you have nothing to do. Only an
  older Octa on the same folder no longer finds the recent files, query
  history and conversations. To go back to one, close Octa and move them from
  `state`, `sql` and `assistant` into the settings folder itself.
- **More columns open as numbers and dates.** Tables from web pages, PDFs, XML
  and fixed-width files are typed like a CSV's instead of being all text.
- **A date with a time zone shows the time as written.** It was shifted to UTC
  before.
- **Multi-search in a folder** is now part of **Chosen places...**, where it
  can include subfolders.
- **Saving into an opened workbook** no longer writes Octa's own colours and
  number formats. A new Excel file still gets them.
- Octa is about 20 MB larger installed.

## Fixes

### Lost or changed data

- **Dates and times came out empty in Parquet and Arrow files.** A value
  written with a `T` (`2026-01-15T14:30:00`) or with a zone (`Z`, `+02:00`)
  was saved as an empty cell, by Save as, `octa --convert` and the MCP tools
  alike, without a word. They are stored now. If you converted such a file
  with 0.22.2 or earlier, convert it again from the original.
- **Text and Markdown files got only the first column** of a table. Text now
  holds every column, separated by tabs, and Markdown a proper table.
- **The MCP tool `transform_columns` did not read dates.** A column cast to a
  date kept its text, which a Parquet file then held as empty cells.
- **Editing a web page's second table in the Raw view** put the first table in
  its place.

### Opening files

- **Files that are not UTF-8 did not open.** CSV, JSON and YAML files in
  Windows-1252 or UTF-16 stopped with an error, and so did JSON with a byte
  order mark. Web pages and DBF files showed broken letters. All of them read
  correctly now, large files included.
- **Decimals in DuckDB files were text**, so they could not be summed. They
  are numbers now.
- **Whole numbers in Excel and ODS files read as `1.0`.** They are whole
  numbers now, and an error cell shows `#DIV/0!` instead of `#ERR: Div0`.
- **The wrong file could end up in front** when several opened at once or a
  download was slow. The one you opened last is in front now.
- **A file that does not exist** is named in the error. Reading a missing
  `.duckdb` file no longer creates an empty one.
- **An address in a mail file was cut short** when it held a comment in
  brackets. `bob@example.co(office).uk` was read as `bob@example.co`, and is
  `bob@example.co.uk` now.
- **Words ran together in mails that are only HTML.** Two lines `One` and `Two`
  came out as `OneTwo`, and so did table cells. Lines and cells are kept apart
  now.

### Tables

- **Change type with several columns selected converted only one.** It
  converts all of them now, in one undo step.
- **A join returned two columns of the same name.** The second one is
  numbered now (`city`, `city_2`). Check scripts that read such a result.
- **A file failed the check against its own JSON Schema** when it held
  decimals or 32-bit numbers.
- **Comparing the schema of a CSV with a typed file** reported a difference
  for every decimal column of another width.
- **Splitting by values such as `Москва`** gave files called `table.csv`. The
  files keep the letters now.

### Databases and cloud

- **Creating or replacing a table in another catalog** of Snowflake,
  Databricks, BigQuery or Trino went to the session's own catalog, or failed.
- **On Windows, the Azure command line tool was not found**, and a console
  window flashed up with every click in the cloud list.
- **Azure and AWS connections were slow**, because each click asked for a new
  sign-in token. Octa keeps it until shortly before it expires.
- **`octa --add-connection` could not add a BigQuery connection that works.**
- **`octa --db-tables` stopped at the first schema the server refused.** It
  names that schema and lists the rest.

### Smaller fixes

- **Edit in a long list in Settings** opened the form out of sight.
- **Recent files** could not be cleared, because the right-click menu closed
  itself. Each entry has a cross now, with **Clear list** at the bottom.
- **`octa ... | head`** ended in a "Broken pipe" error or a crash.
- **The MCP pages** for `copy_db_table` and `list_tables` described what the
  tools did long ago.
