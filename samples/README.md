# Sample files

One openable example of every format Octa reads, so a change to a reader can be
eyeballed in a minute rather than reasoned about.

Open the folder in the sidebar (**File -> Open folder...**) and click down the
list. Everything under `tables/` is the *same eight rows*, so a difference
between two formats is a difference in the format, not in the data.

The binary files go through **Git LFS** (see `.gitattributes` here). A clone
without `git lfs` installed gets pointer files instead of data; `git lfs pull`
fixes that.

## `tables/` - one dataset, every tabular format

Eight products with an integer key, text, a decimal price, a boolean, a date, a
float and a column with empty cells. Enough to show how each format carries
types and nulls.

| File | Format | Worth looking at |
|---|---|---|
| `products.csv` | CSV | The source of every other file here |
| `products.tsv` | TSV | Same, tab separated |
| `western_1252.csv` | CSV, Windows-1252 | A different table on purpose: a German Excel "CSV" save in Windows-1252 with semicolons and decimal commas. Opens as a table and saves back in Windows-1252 |
| `products.json` | JSON | Opens in the JSON tree view, not the grid |
| `products.jsonl` | JSON Lines | One object per line |
| `products.parquet` | Parquet | zstd compressed by default; typed columns |
| `products.arrow` | Arrow IPC | Feather v2 |
| `products.avro` | Avro | Schema travels with the data |
| `products.orc` | ORC | Dates land as text: ORC's Rust writer has no date encoder |
| `products.xlsx` | Excel | One sheet; the multi-sheet path needs a real workbook |
| `takings.xlsx` | Excel, with formulas | A different table on purpose: the `revenue` column and the total row are computed. Hover a cell, or open the Record view (F4), to see the formula behind the value |
| `products.ods` | OpenDocument | Written by Octa's own hand-rolled writer |
| `products.xml` | XML | Row elements, opens in the raw view by default |
| `products.yaml` | YAML | Opens in the raw view by default |
| `products.html` | HTML | A page with one `<table>` and a `<caption>` |
| `products.fwf` | Fixed-width | **No `note` column.** Boundaries are inferred from always-blank positions, and a free-text column with spaces cannot be told from a gap |
| `products.dbf` | dBase | `id` comes back as Numeric, not an integer: DBF's Integer field is 32-bit and Octa widens rather than risk a clamp |
| `products.sav` | SPSS | |
| `products.dta` | Stata | |
| `products.xpt` | SAS transport | Version 5, written by `pyreadstat`; Octa writes the format too. `released` carries a SAS date format, so it opens as a date; `in_stock` is 1/0, SAS has no boolean |
| `products.qvd` | QlikView data | `released` is stored as a number with a date format and opens as a date |
| `products.rds` | R dataset | The tabular subset R can hand over |
| `products.h5` | HDF5 | Three plain datasets plus one compound (record) dataset |
| `products.mat` | MATLAB | Version 5, compressed, written by `scipy.io.savemat`. Four variables: `products` (a struct of columns, opens first), `prices` (a matrix, columns `c1`, `c2`), `names` (text) and `orders` (a struct array) |
| `products.msgpack` | MessagePack | Decoded through the JSON path, so nesting flattens the same way |
| `products.bson` | BSON | Concatenated documents, the shape `mongodump` writes |
| `prices.npy` | NumPy | A single 1-D array: one `value` column |
| `measures.npz` | NumPy zip | Three named arrays, so it opens through the table picker |
| `readings.nc` | NetCDF v3 | A different dataset: twelve hourly readings, because NetCDF is about dimensions |

## `documents/` - formats that are documents, not tables

| File | Format | Worth looking at |
|---|---|---|
| `article.md` | Markdown | Preview / editor / split view, with a Mermaid diagram at the end. Saving writes it back line for line |
| `notes.txt` | Plain text | Raw view, with a tab and a very long line |
| `price_check.py` | Source code | Syntax colouring in the raw view |
| `Dockerfile` | Source code, no extension | Matched by **name**, not extension |
| `config.toml` | TOML | Nested tables and an array of tables, which a flat table has no shape for |
| `analysis.ipynb` | Jupyter notebook | Markdown and code cells, with outputs that survive an edit |
| `coffee.epub` | EPUB | Two chapters, converted to Markdown on load |
| `invoice.pdf` | PDF | Two tables on one page (items, payments), so the table picker opens; the title and headings above them are not part of either |
| `tables.docx` | Word | Three tables: a captioned price list with a repeated header row, a table with merged header cells (two header rows), and one captioned below. All three open in their own tabs. Written by python-docx |
| `tables.odt` | Writer | The same for Writer: a captioned price list with a header row and a table with spanned cells. Written by odfpy |
| `scanned.pdf` | PDF, image only | Stands in for a scanned page: opening it offers text recognition, which then finds no table, because the picture is empty. Both PDFs come from `cargo test --lib write_pdf_samples -- --ignored` |
| `xrechnung-ubl.xml` | E-invoice, XRechnung UBL | A made-up invoice with three lines, written by hand: opens as the Invoice and Invoice lines tables instead of as XML |
| `xrechnung-cii.xml` | E-invoice, XRechnung CII | The same invoice in the CII syntax; both give identical tables, which `einvoice_tests` checks |
| `zugferd.pdf` | E-invoice, ZUGFeRD 2 / Factur-X | A one-page invoice with `xrechnung-cii.xml` attached as `factur-x.xml`: the picker lists Invoice and Invoice lines before the table printed on the page. From `cargo test --lib write_zugferd_sample -- --ignored` |
| `menu-dump.sql` | SQL dump | Opens as **text** by default. **File -> Open as -> SQL dump** reads it as its tables instead |

## `pictures/` - scans and photos, read by text recognition

Drawn, not scanned (Roboto, black on white, about 300 dpi), so they show what
Octa reads at best. From `cargo test --lib write_picture_samples -- --ignored`.

| File | Format | Worth looking at |
|---|---|---|
| `table.png` | Picture | One table: City, Visitors, Share |
| `table-two-pages.tiff` | Picture, several pages | Two pages with one table each, so the table picker opens |
| `scanned-table.pdf` | PDF, image only | The PNG's table as a scanned page: no text layer, only a JPEG |

## `mail/` - mail, calendar and contact files

Each opens as one table per kind of item it holds (Mail, Calendar, Contacts,
Tasks, Notes) plus Attachments, linked to their mail by `mail_id`.

| File | Format | Worth looking at |
|---|---|---|
| `sample.eml` | Email | A mail with an encoded subject and sender name and an attached CSV; opens as two tabs, Mail and Attachments |
| `sample.mbox` | Mailbox | Two messages, one row each |
| `sample.msg` | Outlook item | A mail with a recipient and an attachment |
| `sample.oft` | Outlook template | An appointment whose location is a named property, so it lands in the Calendar table |
| `sample.pst` | Outlook data file | Mail in `Inbox` and `Projects`; opens the table picker, rows carry their folder |
| `sample.olm` | Outlook for Mac export | Mail, an appointment and a contact; the picker lists all three plus Attachments |
| `sample.ics` | iCalendar | A folded title, a zoned time, an all-day event, a weekly rule, an alarm and a to-do, so it opens as Calendar and Tasks |
| `sample.vcs` | vCalendar 1.0 | Quoted-printable text |
| `sample.vcf` | vCard | A 3.0 card and a 2.1 card in quoted-printable |

## `geo/` - geometry

| File | Format | Worth looking at |
|---|---|---|
| `cafes.geojson` | GeoJSON | Three points and a polygon; opens in the Map view |
| `cafes.shp` (+`.shx`, `.dbf`, `.prj`) | Shapefile | Geometry in one file, attributes in the sibling `.dbf` |
| `walk.gpx` | GPX | Two waypoints, a route and a track in two segments: one row per point, plotted in the Map view |
| `trip.kml` | KML | A point, a line, a polygon with a hole inside a folder, and a placemark without a place; lines and polygons are drawn whole in the Map view |
| `cafes.gpkg` | GeoPackage | A SQLite database with the standard `gpkg_*` metadata, which the picker hides |
| `countries.csv` | CSV | Opens in the Map view's Countries mode: codes, names, other languages and aliases of one country add up, and `Atlantis` and `Germny` land under Not matched |

## `databases/`, `archives/`, and the two directories

| Path | Format | Worth looking at |
|---|---|---|
| `databases/shop.sqlite` | SQLite | Row edits save back as a diff, not a rewrite |
| `databases/shop.duckdb` | DuckDB | Same, and by far the largest file here: DuckDB's page size, not the data |
| `databases/products.accdb` | Microsoft Access | Access 2010 layout, read-only. Two tables: `products` (Currency, Yes/No and Date/Time columns) and `categories` |
| `archives/menu.zip` / `.tar` / `.tgz` | Archive | Listed as rows; **Open selected entry** opens one |
| `archives/products.csv.gz` | gzip | Decompressed transparently; saving re-compresses |
| `archives/products.csv.zst` | zstd | Same |
| `dataset-parts/` | Dataset directory | Two parquet parts as **one** table: right-click the folder -> **Open as dataset...** |
| `delta-table/` | Delta Lake | **File -> Open table folder...**. Three versions (create, append, delete); **File -> Earlier versions** lists them. The first open downloads DuckDB's `delta` extension |
| `iceberg-table/` | Apache Iceberg | Same directory-open path. Two snapshots (3 rows, then one appended). Made with pyiceberg; `metadata/version-hint.text` written by hand, as the SQL catalogue does not write it |
| `lance-table.lance/` | Lance | Same directory-open path, and writable: a save adds a version. Four rows with a `FLOAT[3]` vector, a list and a decimal, in two versions (3 rows, then one appended). Made with the DuckDB CLI's `lance` extension. The first open downloads that extension, about 100 MB |

## `features/` - small tables for trying a feature by hand

Not formats but situations: each file is built so a feature has something
to find. Plain CSV, readable in any editor, except where a feature needs a
spreadsheet.

| File | For | Worth looking at |
|---|---|---|
| `customers.csv` + `orders.csv` | Semi / anti join, test data | Customers 2, 5, 7 and 8 never ordered (anti join finds them); order 107 names customer 9, who does not exist. The pair is also a linked parent and child for **Generate test data** |
| `trades.csv` + `quotes.csv` | As-of join | Join on `ticker` `=` and `time` `>=`: each trade gets the last quote before it. The 08:59 trade is earlier than every quote and INITECH has no quotes, so both stay unmatched; the 09:05 trade hits a quote at exactly the same time |
| `id_checks.csv` | ID checks, Tidy format | Rows C01, C03, C06, C07 are valid; C02 is valid but written untidily (spaces, lower case, dashes, stray blanks); C04 has the last check digit wrong in every column; C05 is one character short; C08 is not even the right shape. The `what_is_wrong` column says which |
| `orders_flat.csv` | Find lookup tables | `customer` decides `name` and `city`. Customer c2 is spelt Mueller twice and Muller once (order 5), so `name` follows it at 88% with one breaking row |
| `access.log` | Log files | nginx combined format: eight requests from three clients, two 404s and one 500. Opens as a table with `status`, `path`, `user_agent` and a `utc_offset` of `+02:00` |
| `app.log` | Log files | Java-style application log. The ERROR at 10:00:07 carries a four-line stack trace that stays in its `message`; the `deploy finished by hand` line fits no entry, so it gets its own row in the `raw` column and a banner counts it |
| `stores.csv` + `regions.geojson` | Spatial join | Six German cities with lat/lon, and two regions: North and South, where South has a hole around Frankfurt. **Inside** gives every store its region except Frankfurt, which sits in the hole |
| `customer_locations.csv` | Spatial join, Nearest | Five customers in German towns. Joined with **Nearest** against `stores.csv`, each gets its closest store and the distance; Freiburg's is 131 km away, so `--within-km 100` leaves it empty |
| `monthly_sales.csv` | Trend and forecast | Four years of monthly sales rising about 1 a month with a summer peak (June) and a small wobble. As a Line chart with **Forecast** 12, the forecast repeats the summer peak a level higher |
| `postcodes.csv` | Value shapes | Ten postcodes written `A-99999` (`D-80331`) and one written bare (`80331`, customer C11). The column funnel's **Shapes** switch shows the two shapes; the Quality Report calls the column `mixed` and lists the stray one |
| `malformed.csv` | CSV repair prompt | A control character in row 2, row 3 with one cell too many, row 4 with one too few (its byte order mark is fine and not flagged). With **Offer repair on malformed files** ticked in Settings, opening it offers the repair. Pinned by `tests/csv_tests.rs`, so do not tidy it |
| `room_bookings.csv` | Timeline view | Room A: bookings 1 and 2 overlap, 2 and 3 only touch (not an overlap). Room B: 5 sits inside 4 and 6 overlaps both. Room C: 7 runs over two days, 8 ends before it starts, 9 has no end (a single point) |
| `title_block.csv` | Header row | Two title lines and a blank line above a `;` header, European numbers. Opens with the title as the first column name; the banner offers the `Region` row, after which `Revenue` and `Share` are numbers |
| `two_row_header.xlsx` | Header row | A title in A1 and a merged `2025` / `2026` row above `Q1 Q2`. The banner offers both rows; the names become `2025 Q1` ... `2026 Q2` |
| `several_tables.xlsx` | Several tables on one sheet | Sheet `Report`: a title, two tables side by side and a third below them whose `double` is a formula. Opens whole, with a banner offering **Open as 3 tables**; sheet `Plain` is one ordinary table and gets none. From `cargo test --lib write_sheet_tables_sample -- --ignored` |
| `hidden_and_merged.xlsx` | Hidden rows and merged cells | Sheet `Data`: rows 4 and 6 and column C (`region`) hidden, `North` merged over C2:C4, `name` merged over the header B1:C1. Opens with the two rows and the column hidden, `North` in each of the three rows, a banner saying what Excel hides; sheets `Secret` (hidden) and `Deep` (very hidden) open too, their tabs say so on hover. From `cargo test --lib write_hidden_and_merged_sample -- --ignored` |
| `payments.csv` | SEPA transfer file | Four payees with spaced and unspaced IBANs from four countries, umlauts, accents and `&` in names (written in the SEPA character set), a comma inside a quoted reference and one row without a reference. Pay with `payee`, `iban`, `amount`, `reference` and `invoice` as end-to-end ID. Hand-written |
| `units.csv` | Convert units | `weight` names its unit in each cell (`12 kg`, `500g`, `5.5 lbs`, `1,5 kg`, `3 stone`): converted to lb, P06 has no number, P07 is a length and P08 is empty. `temp_f` is bare Fahrenheit for **One unit**. `distance` takes its unit from `distance_unit`, where `parsec` is not a unit Octa knows. Hand-written |
| `times.csv` | Time and Duration columns | Clock times (with AM/PM and a fraction) and durations in all three spellings, including a negative one and one longer than a day; hand-written. `clock_in` and `clock_out` open as Time, `break`, `worked` and `overtime` as Duration |
| `mixed_time_zones.csv` | Detect dates, Change type | `pickup` mixes UTC, `+02:00` and a value without a zone, `dropoff` mixes UTC and `+02:00`. Detect dates leaves both as text and names their zones, Change type shows them and asks how to read them |

The valid IDs are the standard published test numbers (the ISO example
IBANs, the Visa/Mastercard/Amex test cards, the EAN and ISBN examples), none
belongs to anyone. The generator script checked every verdict in the table
above against its own implementation of each check digit.

## Not here

- **SAS (`.sas7bdat`)** - Octa reads it, but nothing outside SAS writes one, so
  there is no honest way to generate a sample. Point Octa at a real `.sas7bdat`
  if you need to check that reader.
- **Live databases** (Postgres, MySQL, Oracle, Snowflake, ...) - those are
  connections, not files. `servers/` starts every engine that runs in Docker,
  with this folder's `products` table loaded into each: see
  [`servers/README.md`](servers/README.md).

## How these were made

Everything Octa can write came out of Octa itself, which is half the point:

```sh
octa --convert samples/tables/products.csv samples/tables/products.<ext>
octa --sql samples/tables/products.csv -q "SELECT * FROM data" \
     --sql-write-to samples/databases/shop.sqlite --sql-write-table products
```

The read-only formats (`.npy`, `.npz`, `.msgpack`, `.bson`, `.h5`, `.nc`,
`.rds`, `.xpt`, `.qvd`, `.mat`, `.shp`, `.gpkg`, `.epub`, `.docx`, `.odt`, `delta-table/`, `iceberg-table/`) were generated with one-off
Python via `uv run --with <pkg>`, and the plain-text ones were written by hand.
`documents/tables.docx` and `tables.odt` are copies of the test fixtures
`tests/fixtures/doc_tables.*`; the script that wrote them is in
`tests/doc_tables_tests.rs`.
`databases/products.accdb` came from Jackcess, a Java library.
`features/two_row_header.xlsx` needs merged cells, which Octa does not write,
so it came from `openpyxl` the same way.

The text files in `mail/` are copies of the hand-written test fixtures in
`tests/fixtures/mail/` (CRLF line endings, as their RFCs say). The binary ones
come from the same code the reader tests use to build them: `.msg`/`.oft` are
compound files written with `cfb`, `.pst` with `outlook-pst-rw` and `.olm` is a
zip of Outlook for Mac's XML:

```sh
cargo test --lib write_mail_item_samples write_pst_sample write_olm_sample -- --ignored
```
