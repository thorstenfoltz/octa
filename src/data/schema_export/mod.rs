//! Schema export: render an octa `DataTable`'s column list into another
//! language or DSL. Targets currently supported:
//!
//! * SQL DDL (Postgres, MySQL, SQLite, Databricks, Snowflake) -
//!   `CREATE TABLE ...` statements
//! * Pydantic v2 - a `BaseModel` subclass with annotated fields
//! * TypeScript - an `interface` declaration
//! * JSON Schema (draft 2020-12)
//! * Rust - a `struct` with serde derives
//!
//! Each target's `export` function is a pure transformation
//! `(&[ColumnInfo], &str) -> String`. UI lives separately in
//! `src/app/dialogs/schema_export.rs`. The strict separation keeps
//! every renderer integration-testable without a GUI.
//!
//! Adding a new target is a drop-in: create `targets/<name>.rs` with
//! a `pub fn export(columns: &[ColumnInfo], table_name: &str) -> String`,
//! then extend [`SchemaTarget`] with a new variant + the four trivial
//! `match` arms (label, extension, export).
//!
//! Type-name input is the same Arrow-style string we put in
//! `ColumnInfo.data_type` ("Utf8", "Int64", "Timestamp(Microsecond,
//! None)" ...). Unknown types fall through to each target's TEXT-
//! equivalent with a `/* TODO: unknown Arrow type "<name>" */` (or
//! the language's comment equivalent) so the output is never silently
//! wrong.

pub mod json_schema;
pub mod pydantic;
pub mod rust;
pub mod sql;
pub mod typescript;

use crate::data::ColumnInfo;

/// Identifier the user picks in **View -> Export schema as...**.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaTarget {
    PostgresSqlDdl,
    MysqlSqlDdl,
    SqliteSqlDdl,
    DatabricksSqlDdl,
    SnowflakeSqlDdl,
    MssqlSqlDdl,
    PydanticV2,
    TypeScript,
    JsonSchema,
    RustStruct,
}

impl SchemaTarget {
    /// Every target, ordered alphabetically by [`label`](Self::label) -
    /// the order the Export Schema dialog's chip row shows them in.
    /// Adding a new variant flows through automatically; slot it into
    /// its alphabetical position.
    pub const ALL: &'static [SchemaTarget] = &[
        SchemaTarget::DatabricksSqlDdl,
        SchemaTarget::JsonSchema,
        SchemaTarget::MssqlSqlDdl,
        SchemaTarget::MysqlSqlDdl,
        SchemaTarget::PostgresSqlDdl,
        SchemaTarget::PydanticV2,
        SchemaTarget::RustStruct,
        SchemaTarget::SnowflakeSqlDdl,
        SchemaTarget::SqliteSqlDdl,
        SchemaTarget::TypeScript,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::PostgresSqlDdl => "Postgres",
            Self::MysqlSqlDdl => "MySQL",
            Self::SqliteSqlDdl => "SQLite",
            Self::DatabricksSqlDdl => "Databricks",
            Self::SnowflakeSqlDdl => "Snowflake",
            Self::MssqlSqlDdl => "MS SQL Server",
            Self::PydanticV2 => "Pydantic v2",
            Self::TypeScript => "TypeScript interface",
            Self::JsonSchema => "JSON Schema",
            Self::RustStruct => "Rust struct",
        }
    }

    /// File extension the Save-as dialog should default to.
    pub fn extension(self) -> &'static str {
        match self {
            Self::PostgresSqlDdl
            | Self::MysqlSqlDdl
            | Self::SqliteSqlDdl
            | Self::DatabricksSqlDdl
            | Self::SnowflakeSqlDdl
            | Self::MssqlSqlDdl => "sql",
            Self::PydanticV2 => "py",
            Self::TypeScript => "ts",
            Self::JsonSchema => "json",
            Self::RustStruct => "rs",
        }
    }

    /// Render the column list to this target's source. `table_name` is
    /// the identifier used for `CREATE TABLE`, the class / interface /
    /// struct name, etc. Callers typically pass the source filename's
    /// stem (or `"data"` for unsaved tabs).
    pub fn export(self, columns: &[ColumnInfo], table_name: &str) -> String {
        match self {
            Self::PostgresSqlDdl => sql::export_postgres(columns, table_name),
            Self::MysqlSqlDdl => sql::export_mysql(columns, table_name),
            Self::SqliteSqlDdl => sql::export_sqlite(columns, table_name),
            Self::DatabricksSqlDdl => sql::export_databricks(columns, table_name),
            Self::SnowflakeSqlDdl => sql::export_snowflake(columns, table_name),
            Self::MssqlSqlDdl => sql::export_mssql(columns, table_name),
            Self::PydanticV2 => pydantic::export(columns, table_name),
            Self::TypeScript => typescript::export(columns, table_name),
            Self::JsonSchema => json_schema::export(columns, table_name),
            Self::RustStruct => rust::export(columns, table_name),
        }
    }
}

/// Sanitise a string into a safe identifier for a target language.
/// First char must be `[A-Za-z_]`; remaining `[A-Za-z0-9_]`. Anything
/// outside that set becomes `_`. Empty input returns `_`.
pub(crate) fn sanitize_ident(s: &str) -> String {
    if s.is_empty() {
        return "_".to_string();
    }
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.chars().enumerate() {
        let ok = if i == 0 {
            c.is_ascii_alphabetic() || c == '_'
        } else {
            c.is_ascii_alphanumeric() || c == '_'
        };
        out.push(if ok { c } else { '_' });
    }
    out
}

/// A table name as a PascalCase type name (Pydantic class, Rust struct,
/// TypeScript interface): sanitised, split on `_`, each part capitalised.
/// An empty result becomes `Row`; one starting with a digit gets a `Row_`
/// prefix, since none of the three languages allows that.
pub(crate) fn type_name(table_name: &str) -> String {
    let cleaned = sanitize_ident(table_name);
    let mut s = String::with_capacity(cleaned.len());
    for chunk in cleaned.split('_').filter(|c| !c.is_empty()) {
        let mut chars = chunk.chars();
        if let Some(first) = chars.next() {
            for c in first.to_uppercase() {
                s.push(c);
            }
            for c in chars {
                s.push(c);
            }
        }
    }
    if s.is_empty() {
        "Row".to_string()
    } else if s.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("Row_{}", s)
    } else if matches!(
        s.as_str(),
        "None" | "True" | "False" | "Self" | "String" | "Vec"
    ) {
        // A Python constant, or a Rust name the struct's own fields use:
        // `none.csv` must not give `class None`, nor `string.csv` a
        // `struct String` whose fields are itself.
        s + "_"
    } else {
        s
    }
}

/// One field name per column for a language target, in column order: the
/// sanitised name, a `keywords` word with `_` after it (`from` -> `from_`),
/// `fix` applied, then numbered past a name an earlier field took (`a b` and
/// `a_b` both sanitise to `a_b`). A field that is not its column's name gets
/// an alias or rename annotation from the caller.
pub(crate) fn field_names(
    columns: &[ColumnInfo],
    keywords: &[&str],
    fix: impl Fn(String) -> String,
) -> Vec<String> {
    let mut taken: Vec<String> = Vec::with_capacity(columns.len());
    for col in columns {
        let mut name = sanitize_ident(&col.name);
        if keywords.contains(&name.as_str()) {
            name.push('_');
        }
        let name = crate::data::unique_name(&fix(name), |n| taken.iter().any(|t| t == n));
        taken.push(name);
    }
    taken
}

/// Whether `ident` is reserved in any SQL dialect the export writes, so a
/// column called `order`, `group` or `user` is quoted instead of breaking the
/// `CREATE TABLE`. One list for all of them: quoting a word one dialect would
/// have taken bare changes nothing there (see `Dialect::quote_ident`).
pub(crate) fn is_sql_reserved(ident: &str) -> bool {
    SQL_RESERVED
        .binary_search(&ident.to_ascii_uppercase().as_str())
        .is_ok()
}

/// The reserved words of Postgres, MySQL 8, SQL Server, Snowflake and
/// Databricks, and the SQLite keywords its parser refuses as a column name
/// (each tried against SQLite), upper case and sorted for the binary search.
#[rustfmt::skip]
const SQL_RESERVED: &[&str] = &[
    "ACCESSIBLE", "ACCOUNT", "ADD", "ALL", "ALTER", "ANALYSE", "ANALYZE", "AND", "ANTI", "ANY",
    "ARRAY", "AS", "ASC", "ASENSITIVE", "ASYMMETRIC", "AUTHORIZATION", "AUTOINCREMENT", "BACKUP",
    "BEFORE", "BEGIN", "BETWEEN", "BIGINT", "BINARY", "BLOB", "BOTH", "BREAK", "BROWSE", "BULK",
    "BY", "CALL", "CASCADE", "CASE", "CAST", "CHANGE", "CHAR", "CHARACTER", "CHECK", "CHECKPOINT",
    "CLOSE", "CLUSTERED", "COALESCE", "COLLATE", "COLLATION", "COLUMN", "COMMIT", "COMPUTE",
    "CONCURRENTLY", "CONDITION", "CONNECT", "CONNECTION", "CONSTRAINT", "CONTAINS", "CONTAINSTABLE",
    "CONTINUE", "CONVERT", "CREATE", "CROSS", "CUBE", "CUME_DIST", "CURRENT", "CURRENT_CATALOG",
    "CURRENT_DATE", "CURRENT_ROLE", "CURRENT_SCHEMA", "CURRENT_TIME", "CURRENT_TIMESTAMP",
    "CURRENT_USER", "CURSOR", "DATABASE", "DATABASES", "DAY_HOUR", "DAY_MICROSECOND", "DAY_MINUTE",
    "DAY_SECOND", "DBCC", "DEALLOCATE", "DEC", "DECIMAL", "DECLARE", "DEFAULT", "DEFERRABLE",
    "DELAYED", "DELETE", "DENSE_RANK", "DENY", "DESC", "DESCRIBE", "DETERMINISTIC", "DISK",
    "DISTINCT", "DISTINCTROW", "DISTRIBUTED", "DIV", "DO", "DOUBLE", "DROP", "DUAL", "DUMP", "EACH",
    "ELSE", "ELSEIF", "EMPTY", "ENCLOSED", "END", "ERRLVL", "ESCAPE", "ESCAPED", "EXCEPT", "EXEC",
    "EXECUTE", "EXISTS", "EXIT", "EXPLAIN", "EXTERNAL", "FALSE", "FETCH", "FILE", "FILLFACTOR",
    "FIRST_VALUE", "FLOAT", "FLOAT4", "FLOAT8", "FOLLOWING", "FOR", "FORCE", "FOREIGN", "FREETEXT",
    "FREETEXTTABLE", "FREEZE", "FROM", "FULL", "FULLTEXT", "FUNCTION", "GENERATED", "GET", "GOTO",
    "GRANT", "GROUP", "GROUPING", "GROUPS", "GSCLUSTER", "HAVING", "HIGH_PRIORITY", "HOLDLOCK",
    "HOUR_MICROSECOND", "HOUR_MINUTE", "HOUR_SECOND", "IDENTITY", "IDENTITYCOL", "IDENTITY_INSERT",
    "IF", "IGNORE", "ILIKE", "IN", "INCREMENT", "INDEX", "INFILE", "INITIALLY", "INNER", "INOUT",
    "INSENSITIVE", "INSERT", "INT", "INT1", "INT2", "INT3", "INT4", "INT8", "INTEGER", "INTERSECT",
    "INTERVAL", "INTO", "IO_AFTER_GTIDS", "IO_BEFORE_GTIDS", "IS", "ISNULL", "ISSUE", "ITERATE",
    "JOIN", "JSON_TABLE", "KEY", "KEYS", "KILL", "LAG", "LAST_VALUE", "LATERAL", "LEAD", "LEADING",
    "LEAVE", "LEFT", "LIKE", "LIMIT", "LINEAR", "LINENO", "LINES", "LOAD", "LOCALTIME",
    "LOCALTIMESTAMP", "LOCK", "LONG", "LONGBLOB", "LONGTEXT", "LOOP", "LOW_PRIORITY", "MASTER_BIND",
    "MASTER_SSL_VERIFY_SERVER_CERT", "MATCH", "MAXVALUE", "MEDIUMBLOB", "MEDIUMINT", "MEDIUMTEXT",
    "MERGE", "MIDDLEINT", "MINUS", "MINUTE_MICROSECOND", "MINUTE_SECOND", "MOD", "MODIFIES",
    "NATIONAL", "NATURAL", "NOCHECK", "NONCLUSTERED", "NOT", "NOTHING", "NOTNULL",
    "NO_WRITE_TO_BINLOG", "NTH_VALUE", "NTILE", "NULL", "NULLIF", "NUMERIC", "OF", "OFF", "OFFSET",
    "OFFSETS", "ON", "ONLY", "OPEN", "OPENDATASOURCE", "OPENQUERY", "OPENROWSET", "OPENXML",
    "OPTIMIZE", "OPTIMIZER_COSTS", "OPTION", "OPTIONALLY", "OR", "ORDER", "ORGANIZATION", "OUT",
    "OUTER", "OUTFILE", "OVER", "OVERLAPS", "PARTITION", "PERCENT", "PERCENT_RANK", "PIVOT",
    "PLACING", "PLAN", "PRECISION", "PRIMARY", "PRINT", "PROC", "PROCEDURE", "PUBLIC", "PURGE",
    "QUALIFY", "RAISERROR", "RANGE", "RANK", "READ", "READS", "READTEXT", "READ_WRITE", "REAL",
    "RECONFIGURE", "RECURSIVE", "REFERENCES", "REGEXP", "RELEASE", "RENAME", "REPEAT", "REPLACE",
    "REPLICATION", "REQUIRE", "RESIGNAL", "RESTORE", "RESTRICT", "RETURN", "RETURNING", "REVERT",
    "REVOKE", "RIGHT", "RLIKE", "ROLLBACK", "ROW", "ROWCOUNT", "ROWGUIDCOL", "ROWS", "ROW_NUMBER",
    "RULE", "SAMPLE", "SAVE", "SCHEMA", "SCHEMAS", "SECOND_MICROSECOND", "SECURITYAUDIT", "SELECT",
    "SEMANTICKEYPHRASETABLE", "SEMANTICSIMILARITYDETAILSTABLE", "SEMANTICSIMILARITYTABLE", "SEMI",
    "SENSITIVE", "SEPARATOR", "SESSION_USER", "SET", "SETUSER", "SHOW", "SHUTDOWN", "SIGNAL",
    "SIMILAR", "SMALLINT", "SOME", "SPATIAL", "SPECIFIC", "SQL", "SQLEXCEPTION", "SQLSTATE",
    "SQLWARNING", "SQL_BIG_RESULT", "SQL_CALC_FOUND_ROWS", "SQL_SMALL_RESULT", "SSL", "START",
    "STARTING", "STATISTICS", "STORED", "STRAIGHT_JOIN", "SYMMETRIC", "SYSTEM", "SYSTEM_USER",
    "TABLE", "TABLESAMPLE", "TERMINATED", "TEXTSIZE", "THEN", "TINYBLOB", "TINYINT", "TINYTEXT",
    "TO", "TOP", "TRAILING", "TRAN", "TRANSACTION", "TRIGGER", "TRUE", "TRUNCATE", "TRY_CAST",
    "TRY_CONVERT", "TSEQUAL", "UNDO", "UNION", "UNIQUE", "UNLOCK", "UNPIVOT", "UNSIGNED", "UPDATE",
    "UPDATETEXT", "USAGE", "USE", "USER", "USING", "UTC_DATE", "UTC_TIME", "UTC_TIMESTAMP",
    "VALUES", "VARBINARY", "VARCHAR", "VARCHARACTER", "VARIADIC", "VARYING", "VERBOSE", "VIEW",
    "VIRTUAL", "WAITFOR", "WHEN", "WHENEVER", "WHERE", "WHILE", "WINDOW", "WITH", "WITHIN", "WRITE",
    "WRITETEXT", "XOR", "YEAR_MONTH", "ZEROFILL",
];

/// Whether `s` is already a valid identifier per [`sanitize_ident`]'s
/// rules - used to decide whether a generated alias / rename
/// annotation is needed.
pub(crate) fn is_safe_ident(s: &str) -> bool {
    !s.is_empty()
        && s.chars().enumerate().all(|(i, c)| {
            if i == 0 {
                c.is_ascii_alphabetic() || c == '_'
            } else {
                c.is_ascii_alphanumeric() || c == '_'
            }
        })
}

/// Pick a fallback when the data_type string isn't recognised. Each
/// target has its own TEXT-equivalent and comment syntax for the
/// `unknown:` annotation.
pub(crate) fn unknown_marker(data_type: &str) -> String {
    format!("unknown Arrow type \"{}\"", data_type)
}
