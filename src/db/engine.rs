//! The engines Octa connects to, and what each one can and cannot do:
//! labels, ports, identifier quoting, auth methods, catalog levels.

use serde::{Deserialize, Serialize};

use super::DbAuthKind;

/// Supported database engines.
/// What a query for an engine is written in ([`DbEngine::query_language`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QueryLanguage {
    /// SQL, or the engine's own dialect of it (CQL, PartiQL).
    #[default]
    Sql,
    /// MongoDB's, as `mongosh` writes it: `db.orders.find({ .. })`.
    MongoShell,
}

/// How a service bills the queries Octa sends, for the summary shown before
/// a run. `None` from [`DbEngine::charge`]: the server costs the same however
/// much it is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Charge {
    /// By the bytes a query reads (BigQuery, Athena).
    BytesScanned,
    /// By the time the warehouse runs (Snowflake, Databricks).
    ComputeTime,
    /// Per request (DynamoDB, Cosmos DB, Firestore).
    PerRequest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum DbEngine {
    #[default]
    Postgres,
    MySql,
    Mssql,
    Oracle,
    Redshift,
    CockroachDb,
    YugabyteDb,
    Hana,
    ClickHouse,
    Exasol,
    Trino,
    Athena,
    Snowflake,
    Databricks,
    BigQuery,
    MongoDb,
    Cassandra,
    Elasticsearch,
    OpenSearch,
    DynamoDb,
    CosmosDb,
    Firestore,
    DuckDb,
    Sqlite,
}

impl DbEngine {
    pub const ALL: &[DbEngine] = &[
        DbEngine::Postgres,
        DbEngine::MySql,
        DbEngine::Mssql,
        DbEngine::Oracle,
        DbEngine::Redshift,
        DbEngine::CockroachDb,
        DbEngine::YugabyteDb,
        DbEngine::Hana,
        DbEngine::ClickHouse,
        DbEngine::Exasol,
        DbEngine::Trino,
        DbEngine::Athena,
        DbEngine::Snowflake,
        DbEngine::Databricks,
        DbEngine::BigQuery,
        DbEngine::MongoDb,
        DbEngine::Cassandra,
        DbEngine::Elasticsearch,
        DbEngine::OpenSearch,
        DbEngine::DynamoDb,
        DbEngine::CosmosDb,
        DbEngine::Firestore,
        DbEngine::DuckDb,
        DbEngine::Sqlite,
    ];

    /// Human-readable label for pickers and status lines.
    pub fn label(self) -> &'static str {
        match self {
            DbEngine::Postgres => "PostgreSQL",
            DbEngine::MySql => "MySQL / MariaDB",
            DbEngine::Mssql => "SQL Server",
            DbEngine::Oracle => "Oracle",
            DbEngine::Redshift => "Amazon Redshift",
            DbEngine::CockroachDb => "CockroachDB",
            DbEngine::YugabyteDb => "YugabyteDB",
            DbEngine::Hana => "SAP HANA",
            DbEngine::MongoDb => "MongoDB",
            DbEngine::Cassandra => "Apache Cassandra",
            DbEngine::Elasticsearch => "Elasticsearch",
            DbEngine::OpenSearch => "OpenSearch",
            DbEngine::DynamoDb => "Amazon DynamoDB",
            DbEngine::CosmosDb => "Azure Cosmos DB",
            DbEngine::Firestore => "Google Firestore",
            DbEngine::ClickHouse => "ClickHouse",
            DbEngine::Exasol => "Exasol",
            DbEngine::Trino => "Trino",
            DbEngine::Athena => "Amazon Athena",
            DbEngine::Snowflake => "Snowflake",
            DbEngine::Databricks => "Databricks",
            DbEngine::BigQuery => "Google BigQuery",
            DbEngine::DuckDb => "DuckDB",
            DbEngine::Sqlite => "SQLite",
        }
    }

    /// The engine's conventional TCP port.
    pub fn default_port(self) -> u16 {
        match self {
            DbEngine::Postgres => 5432,
            DbEngine::MySql => 3306,
            DbEngine::Mssql => 1433,
            DbEngine::Oracle => 1521,
            DbEngine::Redshift => 5439,
            DbEngine::CockroachDb => 26257,
            // YSQL, the PostgreSQL side; 5432 is taken by YugabyteDB's own
            // processes on the same machine.
            DbEngine::YugabyteDb => 5433,
            DbEngine::MongoDb => 27017,
            DbEngine::Cassandra => 9042,
            DbEngine::Elasticsearch | DbEngine::OpenSearch => 9200,
            // HTTPS, which a bare host speaks; 8123 is the plain HTTP port.
            DbEngine::ClickHouse => 8443,
            DbEngine::Exasol => 8563,
            // Trino's own default is 8080, but that is the plaintext port a
            // laptop coordinator listens on; a served cluster is TLS.
            DbEngine::Trino => 8443,
            // HANA Cloud listens on 443; an on-premise server on 3<instance>15
            // (or 3<instance>41 for a tenant), which the field hint names.
            // DynamoDB, Cosmos DB and Firestore are HTTPS services; a local
            // stand-in (DynamoDB Local, the emulators) is given as an address
            // in Host, port included.
            DbEngine::Athena
            | DbEngine::Snowflake
            | DbEngine::Databricks
            | DbEngine::BigQuery
            | DbEngine::Hana
            | DbEngine::DynamoDb
            | DbEngine::CosmosDb
            | DbEngine::Firestore => 443,
            // A file has no port; the field is hidden for these two.
            DbEngine::DuckDb | DbEngine::Sqlite => 0,
        }
    }

    /// Quote an identifier in the engine's own dialect (embedded quote
    /// characters are doubled).
    pub fn quote_ident(self, ident: &str) -> String {
        match self {
            DbEngine::MySql | DbEngine::ClickHouse | DbEngine::Databricks | DbEngine::BigQuery => {
                format!("`{}`", ident.replace('`', "``"))
            }
            DbEngine::Mssql => format!("[{}]", ident.replace(']', "]]")),
            // Postgres and its relatives, Oracle, Exasol, Trino, Snowflake,
            // HANA, Cassandra (CQL), and the document stores (MongoDB,
            // Elasticsearch, OpenSearch, DynamoDB, Cosmos DB, Firestore),
            // whose connectors read the SELECT Octa itself writes for them.
            _ => format!("\"{}\"", ident.replace('"', "\"\"")),
        }
    }

    /// SQL for "this value, as text" - the cast a case-insensitive contains
    /// needs before it can compare a number or a date against a search box.
    ///
    /// Every engine has one; none of them spell it the same way.
    pub(crate) fn as_text(self, expr: &str) -> String {
        match self {
            DbEngine::MySql => format!("CAST({expr} AS CHAR)"),
            DbEngine::Mssql => format!("CAST({expr} AS NVARCHAR(MAX))"),
            DbEngine::Oracle => format!("TO_CHAR({expr})"),
            DbEngine::ClickHouse => format!("toString({expr})"),
            // Databricks (Spark) refuses VARCHAR without a length.
            DbEngine::BigQuery | DbEngine::Databricks => format!("CAST({expr} AS STRING)"),
            // Exasol requires a length; this is its maximum.
            DbEngine::Exasol => format!("CAST({expr} AS VARCHAR(2000000))"),
            // A bare VARCHAR is VARCHAR(256) on Redshift, too short for text.
            DbEngine::Redshift => format!("CAST({expr} AS VARCHAR(65535))"),
            // A bare NVARCHAR is one character long on HANA.
            DbEngine::Hana => format!("TO_NVARCHAR({expr})"),
            // Postgres, Trino, Athena, Snowflake
            _ => format!("CAST({expr} AS VARCHAR)"),
        }
    }

    /// A `WHERE` fragment matching rows where **any** of `columns` contains
    /// `needle`, honouring the search bar's `Aa` toggle.
    ///
    /// The needle becomes a single-quoted literal with its quotes doubled and
    /// its LIKE wildcards escaped, and the identifiers are quoted by the
    /// engine's own rule, so nothing the user typed is ever read as SQL. A
    /// case-insensitive comparison is `UPPER(...) LIKE UPPER(...)` rather than
    /// `ILIKE`, which only Postgres and its relatives have.
    ///
    /// Returns `None` when there are no columns to match against.
    pub fn contains_predicate(
        self,
        columns: &[String],
        needle: &str,
        case_sensitive: bool,
    ) -> Option<String> {
        let needle = needle.trim();
        if needle.is_empty() || columns.is_empty() {
            return None;
        }
        // `\` first, or it would escape the escapes added after it.
        let literal = needle
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
            .replace('\'', "''");
        let clauses: Vec<String> = columns
            .iter()
            .map(|c| {
                let col = self.as_text(&self.quote_ident(c));
                if case_sensitive {
                    format!("{col} LIKE '%{literal}%' ESCAPE '\\'")
                } else {
                    format!("UPPER({col}) LIKE UPPER('%{literal}%') ESCAPE '\\'")
                }
            })
            .collect();
        Some(format!("({})", clauses.join(" OR ")))
    }

    /// Whether a plain `UPDATE ... WHERE` / `DELETE ... WHERE` edits one row,
    /// which is what the full-row write-back fallback needs.
    ///
    /// ClickHouse spells it `ALTER TABLE ... UPDATE` and applies it
    /// asynchronously, and the three catalog warehouses have limited or
    /// non-transactional DML, so a table without a key stays read-only there
    /// rather than being edited by a statement that may not do what the
    /// confirmation dialog just promised.
    pub fn supports_row_update(self) -> bool {
        matches!(
            self,
            DbEngine::Postgres
                | DbEngine::MySql
                | DbEngine::Mssql
                | DbEngine::Oracle
                | DbEngine::Redshift
                | DbEngine::CockroachDb
                | DbEngine::YugabyteDb
                | DbEngine::Hana
                | DbEngine::Exasol
                | DbEngine::DuckDb
                | DbEngine::Sqlite
        )
    }

    /// Whether Save to database can update the rows that are already there by
    /// their key: an UPDATE per row, a MERGE on the warehouses, or the document
    /// store's own write by id. ClickHouse changes rows in the background
    /// (`ALTER TABLE ... UPDATE`), after the save has said it is done.
    pub fn supports_upsert(self) -> bool {
        self != DbEngine::ClickHouse
    }

    /// Whether an update finds the rows by the store's own key and by no other
    /// columns: the document stores' id, Cassandra's primary key.
    pub fn updates_by_own_key(self) -> bool {
        self.stores_documents() || self == DbEngine::Cassandra
    }

    /// Whether the server itself keeps a connection without "Allow writes"
    /// from writing: a read-only session on PostgreSQL and MySQL / MariaDB,
    /// ClickHouse's `readonly` setting, and on SQL Server a transaction that
    /// is rolled back after every batch. The others rely on Octa's check of
    /// the statement and on the rights of the database user. DuckDB and SQLite
    /// open a read-only connection's file read-only.
    pub fn enforces_read_only(self) -> bool {
        matches!(
            self,
            DbEngine::Postgres
                | DbEngine::CockroachDb
                | DbEngine::YugabyteDb
                | DbEngine::MySql
                | DbEngine::Mssql
                | DbEngine::ClickHouse
                | DbEngine::DuckDb
                | DbEngine::Sqlite
        )
    }

    /// Whether DuckDB can `ATTACH` this engine natively (via its
    /// `postgres`/`mysql` extensions). Redshift and YugabyteDB speak the
    /// Postgres wire protocol so they ride the same extension. CockroachDB
    /// does too, but refuses the binary `COPY` the extension reads with
    /// (checked against v26.4), so its tables are fetched one by one.
    pub fn duckdb_attachable(self) -> bool {
        matches!(
            self,
            DbEngine::Postgres | DbEngine::MySql | DbEngine::Redshift | DbEngine::YugabyteDb
        )
    }

    /// Auth methods this engine offers, in picker order (first = default).
    pub fn supported_auth(self) -> &'static [DbAuthKind] {
        use DbAuthKind::*;
        match self {
            DbEngine::Postgres | DbEngine::MySql => &[Password, AwsIam, AzureAd, GcpIam],
            DbEngine::Mssql => &[Password, AzureAd],
            // Oracle wallets and Kerberos are out of scope, so password is the
            // whole list rather than the first entry of one.
            DbEngine::Oracle => &[Password],
            DbEngine::Redshift => &[Password, AwsIam],
            DbEngine::ClickHouse | DbEngine::Exasol => &[Password],
            // Each signs in with a user and password (SCRAM on CockroachDB,
            // YugabyteDB and MongoDB, PasswordAuthenticator on Cassandra);
            // their cloud services use the same, over TLS.
            DbEngine::CockroachDb
            | DbEngine::YugabyteDb
            | DbEngine::Hana
            | DbEngine::MongoDb
            | DbEngine::Cassandra => &[Password],
            // Basic auth over TLS, or the bearer a Trino cluster's OIDC
            // provider issues (browser SSO is the common enterprise setup).
            DbEngine::Trino => &[Password, OAuthBrowser, Token],
            // Athena signs every request; the credentials come from the same
            // chain as the other AWS surfaces, so there is no password to give.
            DbEngine::Athena => &[AwsIam],
            DbEngine::Snowflake => &[KeyPairJwt, Password, OAuthBrowser, OAuthClientCredentials],
            DbEngine::Databricks => &[Token, AzureAd, OAuthClientCredentials, OAuthBrowser],
            DbEngine::BigQuery => &[GcpAdc, GcpServiceAccount],
            // Basic auth (an empty user sends none, for a local server), an
            // Elasticsearch API key, or SigV4 for Amazon OpenSearch Service.
            DbEngine::Elasticsearch => &[Password, Token],
            DbEngine::OpenSearch => &[Password, AwsIam],
            // The AWS chain, or an access key id and secret as user and password.
            DbEngine::DynamoDb => &[AwsIam, Password],
            // The account key as the password, or Microsoft Entra ID.
            DbEngine::CosmosDb => &[Password, AzureAd],
            DbEngine::Firestore => &[GcpAdc, GcpServiceAccount],
            // A file on this computer: nothing to sign in to.
            DbEngine::DuckDb | DbEngine::Sqlite => &[],
        }
    }

    /// Whether this engine has a top `catalog` level above `schema`
    /// (`catalog.schema.table`) that Octa browses. Snowflake (database),
    /// Databricks (catalog), BigQuery (project). The other engines are either
    /// two-level or reach only their connected database.
    pub fn has_catalogs(self) -> bool {
        matches!(
            self,
            DbEngine::Trino | DbEngine::Snowflake | DbEngine::Databricks | DbEngine::BigQuery
        )
    }

    /// How this service bills a query, for the Before-running summary.
    /// Databricks is here although the app's auto-refresh does not treat it
    /// as billed (`app::live::is_billed`): a run may start its warehouse.
    pub fn charge(self) -> Option<Charge> {
        match self {
            DbEngine::BigQuery | DbEngine::Athena => Some(Charge::BytesScanned),
            DbEngine::Snowflake | DbEngine::Databricks => Some(Charge::ComputeTime),
            DbEngine::DynamoDb | DbEngine::CosmosDb | DbEngine::Firestore => {
                Some(Charge::PerRequest)
            }
            _ => None,
        }
    }

    /// Whether the engine reaches its results by asking "are you done yet?"
    /// over HTTP, which is what makes a give-up point Octa's to choose.
    ///
    /// These five submit a statement and then poll (or, for Trino, follow a
    /// chain of `nextUri` links) until the server says it has finished. The
    /// wire protocols block on a socket inside their driver instead, so their
    /// timeout belongs to the driver and the server, not to
    /// `query_timeout_secs`, and the Settings field is hidden for them rather
    /// than shown doing nothing.
    pub fn polls_for_results(self) -> bool {
        matches!(
            self,
            DbEngine::Trino
                | DbEngine::Athena
                | DbEngine::Snowflake
                | DbEngine::Databricks
                | DbEngine::BigQuery
        )
    }

    /// Whether the engine has foreign keys to read at all. ClickHouse is the
    /// one that does not: it has no referential constraints of any kind, so
    /// there is nothing for the relationship map to ask it. The rest declare
    /// them, though Redshift, Snowflake and BigQuery accept a declaration
    /// without enforcing it.
    pub fn has_foreign_keys(self) -> bool {
        !matches!(
            self,
            DbEngine::ClickHouse
                | DbEngine::Trino
                | DbEngine::Athena
                | DbEngine::MongoDb
                | DbEngine::Cassandra
                | DbEngine::Elasticsearch
                | DbEngine::OpenSearch
                | DbEngine::DynamoDb
                | DbEngine::CosmosDb
                | DbEngine::Firestore
        )
    }

    /// Whether a declared foreign key is also a fact about the rows.
    ///
    /// The four warehouses accept `REFERENCES` and never check it, so a child
    /// value pointing at a parent that does not exist is possible there. That
    /// is the difference between reading the catalog and measuring the data,
    /// and it is why the relationship map offers to measure.
    pub fn enforces_foreign_keys(self) -> bool {
        matches!(
            self,
            DbEngine::Postgres
                | DbEngine::CockroachDb
                | DbEngine::YugabyteDb
                | DbEngine::Hana
                | DbEngine::MySql
                | DbEngine::Mssql
                | DbEngine::Oracle
                | DbEngine::Exasol
                | DbEngine::DuckDb
        )
    }

    /// A database file on this computer (DuckDB, SQLite) rather than a
    /// server: the connection holds a path, opens it per action, and has no
    /// host, port, sign-in, tunnel or SSL mode.
    pub fn is_file(self) -> bool {
        matches!(self, DbEngine::DuckDb | DbEngine::Sqlite)
    }

    /// Whether a connection cannot be saved without a Host. DynamoDB,
    /// Firestore and Athena reach the cloud service when it is empty (an
    /// address is only for DynamoDB Local or an emulator), and BigQuery
    /// never reads it. The Database field is never demanded on a server:
    /// the engines that need one refuse at connect and say what to put there.
    pub fn needs_host(self) -> bool {
        !self.is_file()
            && !matches!(
                self,
                DbEngine::DynamoDb | DbEngine::Firestore | DbEngine::Athena | DbEngine::BigQuery
            )
    }

    /// Whether sort, filter and the analyses run as SQL on the connection.
    ///
    /// SQLite is the one that does not: the bundled build has no math
    /// functions (no square root, standard deviation or percentile), no
    /// `md5` and no regex, its `LIKE` ignores ASCII case only and `lower()`
    /// knows ASCII only, so half of the dialect would be missing or wrong. A
    /// SQLite tab works on the rows it loaded, like a file tab.
    ///
    /// MongoDB and Cassandra do not either: MongoDB has no SQL, and CQL
    /// filters and groups only on key columns and joins nothing. Nor do the
    /// other document stores: their SQL dialects (Elasticsearch, OpenSearch,
    /// PartiQL on DynamoDB, Cosmos DB's) lack joins and most of what the
    /// analyses send, and Firestore has none.
    pub fn pushes_down(self) -> bool {
        !matches!(
            self,
            DbEngine::Sqlite
                | DbEngine::MongoDb
                | DbEngine::Cassandra
                | DbEngine::Elasticsearch
                | DbEngine::OpenSearch
                | DbEngine::DynamoDb
                | DbEngine::CosmosDb
                | DbEngine::Firestore
        )
    }

    /// What the user writes a query in for this engine: in the SQL editor's
    /// **Run on**, `--db-query` and `query_db`. Each engine's own language,
    /// since that is what its users already write: Cassandra's CQL,
    /// Elasticsearch's and OpenSearch's SQL, DynamoDB's PartiQL and Cosmos
    /// DB's SQL count as SQL, MongoDB's is its own. Firestore has none (its
    /// queries are built in code), so `None`: its collections reach SQL
    /// through a library.
    pub fn query_language(self) -> Option<QueryLanguage> {
        use DbEngine::*;
        match self {
            MongoDb => Some(QueryLanguage::MongoShell),
            Firestore => None,
            Postgres | MySql | Mssql | Oracle | Redshift | CockroachDb | YugabyteDb | Hana
            | ClickHouse | Exasol | Trino | Athena | Snowflake | Databricks | BigQuery
            | Cassandra | Elasticsearch | OpenSearch | DynamoDb | CosmosDb | DuckDb | Sqlite => {
                Some(QueryLanguage::Sql)
            }
        }
    }

    /// Whether a table's rows are documents that may each hold other fields
    /// (MongoDB, Elasticsearch, OpenSearch, DynamoDB, Cosmos DB, Firestore).
    /// Its tab shows them in the JSON view and holds the first page only: a
    /// later page can bring fields the tab has no column for.
    pub fn stores_documents(self) -> bool {
        matches!(
            self,
            DbEngine::MongoDb
                | DbEngine::Elasticsearch
                | DbEngine::OpenSearch
                | DbEngine::DynamoDb
                | DbEngine::CosmosDb
                | DbEngine::Firestore
        )
    }

    /// Whether a write can make the table it writes into (Create, Replace).
    /// Cassandra cannot: CQL makes a table only with a primary key, which
    /// Octa has no way to choose. Writes there append to a table made first.
    pub fn creates_tables(self) -> bool {
        self != DbEngine::Cassandra
    }

    /// Whether a table tab can be edited and saved back cell by cell.
    /// MongoDB, Cassandra and the other document stores cannot (yet): their
    /// saves are not one transaction with a conflict check, which is what the
    /// editing save promises. Their tabs open read-only and skip the key
    /// lookup.
    pub fn edits_rows(self) -> bool {
        !matches!(
            self,
            DbEngine::MongoDb
                | DbEngine::Cassandra
                | DbEngine::Elasticsearch
                | DbEngine::OpenSearch
                | DbEngine::DynamoDb
                | DbEngine::CosmosDb
                | DbEngine::Firestore
        )
    }
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod engine_tests;
