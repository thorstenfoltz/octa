//! SQL dump reader: the three dump flavours people are actually sent, opened
//! through the same registry-by-name path the **Open as** menu uses.

use octa::data::CellValue;
use octa::formats::{FormatReader, FormatRegistry};

/// A `mysqldump`, with everything that makes one hard: conditional comments,
/// `AUTO_INCREMENT`, per-column `COLLATE` / `CHARACTER SET` / `COMMENT`, an
/// `enum` type, MySQL-only `KEY` clauses, table options after the closing
/// paren, `LOCK TABLES`, and backslash escapes in the data.
const MYSQL: &str = r#"-- MySQL dump 10.13  Distrib 8.0.36, for Linux (x86_64)
--
-- Host: localhost    Database: shop
-- ------------------------------------------------------
/*!40101 SET @OLD_CHARACTER_SET_CLIENT=@@CHARACTER_SET_CLIENT */;
/*!40103 SET TIME_ZONE='+00:00' */;

DROP TABLE IF EXISTS `customers`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `customers` (
  `id` int NOT NULL AUTO_INCREMENT,
  `name` varchar(100) COLLATE utf8mb4_unicode_ci NOT NULL COMMENT 'full name',
  `email` varchar(255) CHARACTER SET utf8mb4 DEFAULT NULL,
  `tier` enum('free','pro') NOT NULL DEFAULT 'free',
  `spent` decimal(10,2) DEFAULT '0.00',
  `created_at` datetime DEFAULT current_timestamp() ON UPDATE current_timestamp(),
  PRIMARY KEY (`id`),
  UNIQUE KEY `email` (`email`),
  KEY `idx_name` (`name`)
) ENGINE=InnoDB AUTO_INCREMENT=4 DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

LOCK TABLES `customers` WRITE;
/*!40000 ALTER TABLE `customers` DISABLE KEYS */;
INSERT INTO `customers` VALUES
(1,'Ada Lovelace','ada@example.com','pro',12.50,'2024-01-02 10:00:00'),
(2,'O\'Brien; Sean','sean@example.com','free',0.00,'2024-02-03 11:30:00'),
(3,'Line\nBreak',NULL,'free',0.00,'2024-03-04 12:00:00'),
(4,'back\\slash','b@example.com','pro',7.25,'2024-04-05 09:00:00');
/*!40000 ALTER TABLE `customers` ENABLE KEYS */;
UNLOCK TABLES;

DROP TABLE IF EXISTS `notes`;
CREATE TABLE `notes` (
  `id` int NOT NULL AUTO_INCREMENT,
  `body` text,
  PRIMARY KEY (`id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
INSERT INTO `notes` VALUES (1,'first');
"#;

/// A default `pg_dump`: schema-qualified names, `SET` preamble, a type SQLite
/// cannot spell, `COPY ... FROM stdin` for the data, and statements that only
/// Postgres can run.
fn pg_dump() -> String {
    // Written with explicit escapes: the COPY body is tab-separated, and a
    // literal tab in the source would be invisible and easy to reformat away.
    [
        "--",
        "-- PostgreSQL database dump",
        "--",
        "",
        // pg_dump 17.6 and newer open with this. It is a psql meta-command,
        // not SQL, and glued itself to the next statement until the reader
        // learned to skip it.
        "\\restrict XqtSEwFIAJ4lVXvFP27NbJOeJrgmwTjeJtjQuWA8jGXBpZFe",
        "",
        "SET statement_timeout = 0;",
        "SET standard_conforming_strings = on;",
        "SELECT pg_catalog.set_config('search_path', '', false);",
        "",
        "--",
        "-- Name: orders; Type: TABLE; Schema: public; Owner: postgres",
        "--",
        "",
        "CREATE TABLE public.orders (",
        "    id integer NOT NULL,",
        "    customer text NOT NULL,",
        "    placed_at timestamp with time zone,",
        "    total numeric(10,2)",
        ");",
        "",
        "ALTER TABLE public.orders OWNER TO postgres;",
        "",
        "--",
        "-- Data for Name: orders; Type: TABLE DATA; Schema: public",
        "--",
        "",
        "COPY public.orders (id, customer, placed_at, total) FROM stdin;",
        "1\tAda\t2024-01-02 10:00:00+00\t12.50",
        "2\tSean\t\\N\t0.00",
        "3\tTab\\there\t2024-03-04 12:00:00+00\t5.00",
        "\\.",
        "",
        "ALTER TABLE ONLY public.orders ADD CONSTRAINT orders_pkey PRIMARY KEY (id);",
        "",
    ]
    .join("\n")
}

/// What `sqlite3 db .dump` writes: plain SQL, plus the transaction wrapper.
const SQLITE: &str = r#"PRAGMA foreign_keys=OFF;
BEGIN TRANSACTION;
CREATE TABLE items (id INTEGER PRIMARY KEY, label TEXT, qty INTEGER);
INSERT INTO items VALUES(1,'bolt',10);
INSERT INTO items VALUES(2,'nut; washer',4);
COMMIT;
"#;

fn write(dir: &std::path::Path, name: &str, body: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    path
}

fn reader() -> &'static dyn FormatReader {
    // Leaked on purpose: a test helper that hands out a registry-owned
    // reference needs the registry to outlive the borrow.
    let reg = Box::leak(Box::new(FormatRegistry::new()));
    reg.reader_by_name("SQL dump")
        .expect("the SQL dump reader must be registered under this name")
}

/// The whole point of the design: `.sql` keeps opening as text, and the dump
/// reader is reached only by name.
#[test]
fn a_sql_file_still_opens_as_text_by_extension() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(dir.path(), "dump.sql", SQLITE);
    let reg = FormatRegistry::new();
    assert_eq!(
        reg.reader_for_path(&path).map(|r| r.name().to_string()),
        Some("Text".to_string()),
        "opening a .sql by extension must not replay it"
    );
    assert!(
        reg.reader_by_name("SQL dump").is_some(),
        "but it must be reachable by name"
    );
}

#[test]
fn a_mysqldump_opens_as_its_tables() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(dir.path(), "shop.sql", MYSQL);
    let r = reader();

    let tables = r.list_tables(&path).unwrap().expect("tables");
    let names: Vec<&str> = tables.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, vec!["customers", "notes"]);

    let customers = &tables[0];
    let cols: Vec<&str> = customers.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        cols,
        vec!["id", "name", "email", "tier", "spent", "created_at"],
        "MySQL-only KEY clauses must not become columns"
    );
    assert_eq!(customers.row_count, Some(4));

    let table = r.read_table(&path, "customers").unwrap();
    assert_eq!(table.row_count(), 4);
    assert_eq!(
        table.get(0, 1),
        Some(&CellValue::String("Ada Lovelace".into()))
    );
    // The escaped quote and the semicolon inside it: the statement must not
    // have been split there, and the backslash must be gone.
    assert_eq!(
        table.get(1, 1),
        Some(&CellValue::String("O'Brien; Sean".into()))
    );
    // `\n` in a mysqldump is a newline, not the two characters.
    assert_eq!(
        table.get(2, 1),
        Some(&CellValue::String("Line\nBreak".into()))
    );
    assert_eq!(table.get(2, 2), Some(&CellValue::Null));
    // `\\` is one backslash, not two.
    assert_eq!(
        table.get(3, 1),
        Some(&CellValue::String("back\\slash".into()))
    );
}

#[test]
fn a_pg_dump_replays_its_copy_block() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(dir.path(), "orders.sql", &pg_dump());
    let r = reader();

    let tables = r.list_tables(&path).unwrap().expect("tables");
    let names: Vec<&str> = tables.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["orders"],
        "the schema qualifier must be dropped, not kept in the name"
    );

    let table = r.read_table(&path, "orders").unwrap();
    assert_eq!(table.row_count(), 3, "COPY rows are the data of a pg_dump");
    assert_eq!(table.get(0, 1), Some(&CellValue::String("Ada".into())));
    assert_eq!(table.get(1, 2), Some(&CellValue::Null), "\\N is NULL");
    assert_eq!(
        table.get(2, 1),
        Some(&CellValue::String("Tab\there".into())),
        "COPY escapes are decoded"
    );
}

#[test]
fn a_sqlite_dump_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(dir.path(), "items.sql", SQLITE);
    let r = reader();
    let table = r.read_file(&path).unwrap();
    assert_eq!(table.row_count(), 2);
    // A semicolon inside a string literal must not end the statement.
    assert_eq!(
        table.get(1, 1),
        Some(&CellValue::String("nut; washer".into()))
    );
}

/// A dump the reader cannot make sense of has to say so, not open empty.
#[test]
fn a_file_that_is_not_a_dump_explains_itself() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(dir.path(), "notes.sql", "this is not SQL at all\n");
    let err = reader().read_file(&path).unwrap_err();
    let text = format!("{err:#}");
    assert!(
        text.contains("no tables"),
        "unhelpful error for a non-dump: {text}"
    );
}

/// A statement carrying data that will not replay must be counted; noise like
/// `LOCK TABLES` must not be.
#[test]
fn only_lost_data_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(
        dir.path(),
        "partial.sql",
        "CREATE TABLE good (a INTEGER);\n\
         INSERT INTO good VALUES (1);\n\
         LOCK TABLES `good` WRITE;\n\
         INSERT INTO missing_table VALUES (2);\n\
         UNLOCK TABLES;\n",
    );
    let r = reader();
    let table = r.read_file(&path).unwrap();
    assert_eq!(table.row_count(), 1);

    let report = octa::formats::sql_dump_reader::report_for(&path).expect("a report for this file");
    assert_eq!(
        report.skipped.len(),
        1,
        "only the failed INSERT counts, not LOCK/UNLOCK TABLES: {:?}",
        report.skipped
    );
    assert!(report.skipped[0].contains("missing_table"));
    assert!(report.banner().is_some());
}

/// A backslash before a letter of several bytes took one byte of it, which
/// wrote a wrong letter and then cut the text in the middle of the right one.
#[test]
fn a_backslash_before_an_umlaut_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let body = "-- MySQL dump 10.13\n\
        CREATE TABLE `t` (`id` int NOT NULL, `size` enum('S (small)','L') DEFAULT NULL, `v` text);\n\
        INSERT INTO `t` VALUES (1,'S (small)','C:\\Übung \\ß \\😀 a\\\\b');\n";
    let path = write(dir.path(), "umlaut.sql", body);
    let table = reader().read_table(&path, "t").unwrap();
    assert_eq!(table.get(0, 1).unwrap().to_string(), "S (small)");
    assert_eq!(
        table.get(0, 2).unwrap().to_string(),
        "C:\\Übung \\ß \\😀 a\\b"
    );
}

/// `#` was a comment anywhere, so a Postgres view using `#>` lost its `;` and
/// took the next table with it. An empty first value of a `COPY` was taken for
/// a blank line.
#[test]
fn a_postgres_operator_hides_no_table_and_an_empty_first_value_is_a_row() {
    let dir = tempfile::tempdir().unwrap();
    let body = "--\n-- PostgreSQL database dump\n--\n\
        CREATE TABLE public.a (id integer);\n\
        CREATE VIEW public.v AS SELECT (id #> '{b}') FROM public.a;\n\
        CREATE TABLE public.b (note text);\n\
        COPY public.b (note) FROM stdin;\n\nsecond\n\\.\n";
    let path = write(dir.path(), "operator.sql", body);
    let table = reader().read_table(&path, "b").unwrap();
    let notes: Vec<String> = table.rows.iter().map(|r| r[0].to_string()).collect();
    assert_eq!(notes, ["", "second"]);
}

/// A dump changed without changing its length showed its old rows.
#[test]
fn an_edited_dump_of_the_same_length_is_read_again() {
    let dir = tempfile::tempdir().unwrap();
    let body = |n: u8| format!("CREATE TABLE t (id integer);\nINSERT INTO t VALUES ({n});\n");
    let path = write(dir.path(), "same.sql", &body(1));
    let first = |p| reader().read_table(p, "t").unwrap().rows[0][0].clone();
    assert_eq!(first(&path), CellValue::Int(1));
    std::fs::write(&path, body(2)).unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(10);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(later)
        .unwrap();
    assert_eq!(first(&path), CellValue::Int(2));
}

/// Bytes the two ways `mysqldump` writes them: raw behind `_binary`, which is
/// the default and makes the file no UTF-8, and `0x..` with `--hex-blob`. The
/// raw rows were left out, and `0x6974` came in as the number 26996.
#[test]
fn mysql_binary_values_arrive_as_bytes() {
    let head =
        "-- MySQL dump 10.13\nCREATE TABLE `t` (`id` int, `name` text, `b` blob, `on` bit(1));\n";
    let want = vec![0u8, 0xff, b'\'', b'\\', b'\n', b'x'];
    let mut raw =
        format!("{head}INSERT INTO `t` VALUES (1,'M\u{fc}ller 0x41',_binary '").into_bytes();
    raw.extend_from_slice(b"\\0\xff\\'\\\\\\nx',_binary '\x01'),(2,NULL,NULL,_binary '\\0');\n");
    let hex = format!(
        "{head}INSERT INTO `t` VALUES (1,'M\u{fc}ller 0x41',0x00FF275C0A78,0x01),(2,NULL,NULL,0x00);\n"
    );
    for dump in [raw, hex.into_bytes()] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sql");
        std::fs::write(&path, dump).unwrap();
        let t = octa::formats::sql_dump_reader::SqlDumpReader
            .read_table(&path, "t")
            .unwrap();
        let first = [
            CellValue::Int(1),
            CellValue::String("M\u{fc}ller 0x41".into()),
            CellValue::Binary(want.clone()),
            CellValue::Int(1),
        ];
        assert_eq!(t.rows[0], first);
        assert_eq!(t.rows[1][3], CellValue::Int(0));
        assert_eq!(t.columns[3].data_type, "Int64");
    }
}

#[test]
fn postgres_bytea_arrives_as_bytes() {
    let dump = "-- PostgreSQL database dump\nCREATE TABLE public.t (id integer, b bytea, s text);\n\
        COPY public.t (id, b, s) FROM stdin;\n1\t\\\\x4a00ff\t\\\\x4a\n2\t\\N\tb\n3\t\\\\x\tc\n\\.\n";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.sql");
    std::fs::write(&path, dump).unwrap();
    let t = octa::formats::sql_dump_reader::SqlDumpReader
        .read_table(&path, "t")
        .unwrap();
    let bytes: Vec<CellValue> = t.rows.iter().map(|r| r[1].clone()).collect();
    assert_eq!(
        bytes,
        [
            CellValue::Binary(vec![0x4a, 0, 0xff]),
            CellValue::Null,
            CellValue::Binary(Vec::new())
        ]
    );
    assert_eq!(t.rows[0][2], CellValue::String("\\x4a".into()));
}
