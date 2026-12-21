# Which engine for my service

Many managed database services speak the protocol of an engine Octa has, so
you pick that engine in **Settings > Databases** and give the service's
address. This page lists the common ones, what to set for each, and whether
the combination has been tried.

**Tried** says what Octa was actually run against: **Local Docker** means
the server's own image on a developer machine, **Not tried** means the
service speaks the protocol, but nobody has connected Octa to it yet. If one
of the untried ones works for you, or does not, an issue on GitHub helps
everyone else.

For each engine's own fields and behaviour, see
[Database Connections](database-connections.md#connection-examples).

## PostgreSQL engine

| Service                            | What to set                                                                                                                                                                                          | Tried     |
|------------------------------------|------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|-----------|
| Amazon RDS / Aurora for PostgreSQL | Host: the instance or cluster endpoint. Sign in with Password or AWS IAM. For a checked certificate, SSL mode verify-full with Amazon's `global-bundle.pem` as CA file.                              | Not tried |
| Azure Database for PostgreSQL      | Host: `<server>.postgres.database.azure.com`. Sign in with Password or Microsoft Entra. The server requires encryption, so SSL mode prefer or above.                                                 | Not tried |
| Google Cloud SQL for PostgreSQL    | Host: the public IP, or `127.0.0.1` with the Cloud SQL Auth Proxy running. Sign in with Password or Google Cloud SQL IAM.                                                                            | Not tried |
| Google AlloyDB for PostgreSQL      | AlloyDB has private addresses only: reach it through a [jump host](database-connections.md#reaching-a-database-through-a-jump-host) or the AlloyDB Auth Proxy on `127.0.0.1`. Sign in with Password. | Not tried |
| Azure Cosmos DB for PostgreSQL     | Host: the coordinator, `c-<cluster>.<id>.postgres.cosmos.azure.com`. Username `citus`, Database `citus`, SSL mode require or above.                                                                  | Not tried |

## MySQL / MariaDB engine

| Service                       | What to set                                                                                                       | Tried                     |
|-------------------------------|-------------------------------------------------------------------------------------------------------------------|---------------------------|
| MariaDB                       | As MySQL.                                                                                                         | Local Docker (MariaDB 11) |
| Amazon RDS / Aurora for MySQL | Host: the instance or cluster endpoint. Sign in with Password or AWS IAM.                                         | Not tried                 |
| Azure Database for MySQL      | Host: `<server>.mysql.database.azure.com`. Sign in with Password or Microsoft Entra.                              | Not tried                 |
| Google Cloud SQL for MySQL    | Host: the public IP, or `127.0.0.1` with the Cloud SQL Auth Proxy. Sign in with Password or Google Cloud SQL IAM. | Not tried                 |

## MongoDB engine

| Service                             | What to set                                                                                                                                                                                                                                       | Tried     |
|-------------------------------------|---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|-----------|
| MongoDB Atlas                       | Host: the part after `mongodb+srv://` in the address Atlas gives, with **DNS seed list** ticked.                                                                                                                                                  | Not tried |
| Azure Cosmos DB for MongoDB (vCore) | Host: `<cluster>.mongocluster.cosmos.azure.com`, with **DNS seed list** ticked. Username and password of the cluster's admin user.                                                                                                                | Not tried |
| Azure Cosmos DB for MongoDB (RU)    | Host: `<account>.mongo.cosmos.azure.com`, Port `10255`, SSL mode require. Username: the account name; password: the primary key from **Connection strings** in the Azure portal.                                                                  | Not tried |
| Amazon DocumentDB                   | Host: the cluster endpoint, Port `27017`. DocumentDB has private addresses only, so go through a [jump host](database-connections.md#reaching-a-database-through-a-jump-host). SSL mode verify-full with Amazon's `global-bundle.pem` as CA file. | Not tried |

Cosmos DB for MongoDB (RU) and DocumentDB refuse a write that asks to be
retried, so Octa never asks.

## Apache Cassandra engine

| Service                              | What to set                                                                                                                                                                         | Tried     |
|--------------------------------------|-------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|-----------|
| Azure Cosmos DB for Apache Cassandra | Host: `<account>.cassandra.cosmos.azure.com`, Port `10350`, SSL mode require. Username: the account name; password: the primary key from **Connection String** in the Azure portal. | Not tried |
| Amazon Keyspaces                     | Host: `cassandra.<region>.amazonaws.com`, Port `9142`, SSL mode require. Username and password: the service-specific credentials of an IAM user.                                    | Not tried |
| ScyllaDB, ScyllaDB Cloud             | As Cassandra.                                                                                                                                                                       | Not tried |

## Elasticsearch and OpenSearch engines

| Service                   | What to set                                                                                                                                         | Tried                          |
|---------------------------|-----------------------------------------------------------------------------------------------------------------------------------------------------|--------------------------------|
| Elasticsearch, self-run   | Host and Port `9200` (HTTPS); without TLS, the whole `http://` address with its port in Host.                                                       | Local Docker (Elasticsearch 9) |
| OpenSearch, self-run      | As Elasticsearch, with the OpenSearch engine.                                                                                                       | Local Docker (OpenSearch 3)    |
| Elastic Cloud             | Host: the deployment's Elasticsearch endpoint, Port `443`. Sign in with an API key (Personal access token) or the `elastic` user's password.        | Not tried                      |
| Amazon OpenSearch Service | Host: the domain endpoint, Port `443`, OpenSearch engine. Sign in with AWS IAM, or with Password as the master user of fine-grained access control. | Not tried                      |

OpenSearch Serverless is not supported.

## Services with an engine of their own

**Amazon DynamoDB**, **Azure Cosmos DB** for NoSQL and **Google Firestore**
have their own engines. Each was tried against its local stand-in in Docker
(DynamoDB Local, the Cosmos DB emulator, the Firestore emulator), not yet
against the service in the cloud. The emulators skip some of the service's
checks: the Cosmos DB emulator accepts any key, for example, so Octa's
signing of a Cosmos DB request is checked against Microsoft's published
example instead.

**Snowflake**, **Databricks**, **Google BigQuery**, **Amazon Redshift** and
**Amazon Athena** exist only in the cloud; see their sections in
[Database Connections](database-connections.md#connection-examples).

## See also

- [Database Connections](database-connections.md): every engine's fields,
  sign-in methods and encryption.
- [Reaching a database through a jump host](database-connections.md#reaching-a-database-through-a-jump-host),
  for services with private addresses only.
