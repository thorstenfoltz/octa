# Test servers

A database server for every engine Octa can reach that runs in Docker, each
with the sample table `products` (the eight rows of `../tables/products.csv`)
loaded by Octa itself. Use them to try a connection, a copy between two
engines, or a change to a connector, without an account anywhere.

Needs Docker with Compose, and an Octa binary: `$OCTA`, else `octa` on your
PATH, else `target/release/octa` (`cargo build --release`). An installed Octa
older than 0.23.0 does not know Elasticsearch, OpenSearch, DynamoDB, Cosmos DB
or Firestore; point `OCTA` at a newer build for those.

## Start

```bash
./up.sh                    # every default server
./up.sh postgres mongodb   # only these
./up.sh --heavy oracle     # one of the heavy ones (see below)
```

`up.sh` starts the servers, waits until each answers, then saves a connection
for each in a throwaway config folder (your own settings and system keyring
are not touched) and
writes `products` into it. At the end it prints, per server, the address,
user, password and database, and an `octa --add-connection` line to save that
connection in your own Octa. The first start pulls the images, about 25 GB for
all of them.

| Server             | Host port | User       | Password        | Database, table                      |
|--------------------|-----------|------------|-----------------|--------------------------------------|
| PostgreSQL 17      | 55432     | `postgres` | `octa_test_pw`  | `postgres`, `public.products`        |
| MySQL 8            | 53306     | `root`     | `octa_test_pw`  | `octa.products`                      |
| MariaDB 11         | 53307     | `root`     | `octa_test_pw`  | `octa.products`                      |
| SQL Server 2022    | 51433     | `sa`       | `Octa_test_pw1` | `master`, `dbo.products`             |
| ClickHouse         | 58123     | `octa`     | `octa_test_pw`  | `default.products`                   |
| Trino              | 58088     | `octa`     | (none)          | catalog `memory`, `default.products` |
| CockroachDB        | 56257     | `root`     | (any)           | `defaultdb`, `public.products`       |
| YugabyteDB         | 55433     | `yugabyte` | (any)           | `yugabyte`, `public.products`        |
| MongoDB 8          | 57017     | `octa`     | `octa_test_pw`  | `octa.products`                      |
| Cassandra 5        | 59042     | (none)     | (none)          | keyspace `octa`, `products`          |
| Elasticsearch 9    | 59200     | (none)     | (none)          | index `products`                     |
| OpenSearch 3       | 59201     | (none)     | (none)          | index `products`                     |
| DynamoDB Local     | 58000     | (any)      | (any)           | table `products`                     |
| Cosmos DB emulator | 58081     | (none)     | any base64 key  | `octa`, container `products`         |
| Firestore emulator | 58080     | (none)     | (none)          | project `octa-local`, `products`     |

The host is `127.0.0.1` for every server, except four that listen without
TLS, where Octa reaches a host written without a scheme over HTTPS. Write
Trino's and ClickHouse's host as `http://127.0.0.1`, Elasticsearch's as
`http://127.0.0.1:59200` and OpenSearch's as `http://127.0.0.1:59201` (a
search engine takes the port from the address, not from Port). Trino's
catalog `iceberg` is empty and can change rows, which `memory` cannot, so try
Update matching rows there.

Cassandra gets its keyspace and table from `cqlsh` first: CQL creates a table
only with a primary key, which Octa cannot choose.

## Heavy servers

Three images are large or slow to start, so they run only when asked with
`--heavy`: Oracle Database Free 23 (`oracle`, port 51521, user `octa`,
password `octa_test_pw`, service `FREEPDB1`), SAP HANA Express (`hana`, port
39041, user `SYSTEM`, password `Octa_test_pw1`; a 6 GB image needing about
8 GB of memory and several minutes to start) and Exasol (`exasol`, port 58563,
user `sys`, password `exasol`; runs privileged).

## Memory

All default servers together take about 12 GB of memory. Start only the ones
you need if your machine has less.

## Stop

```bash
docker compose -f compose.yaml stop           # stop, keep the data
docker compose -f compose.yaml down -v        # stop and delete everything
```

Add `--profile heavy` to either when the heavy servers ran.

## Not here

Snowflake, Databricks, Google BigQuery, Amazon Redshift and Amazon Athena run
only in the cloud. Which managed services work through which engine is listed
in the docs under *Which engine for my service*.
