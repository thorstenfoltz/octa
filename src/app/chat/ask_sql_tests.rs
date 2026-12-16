use super::*;

fn cols() -> Vec<ColumnInfo> {
    vec![
        ColumnInfo {
            name: "amount".into(),
            data_type: "Int64".into(),
        },
        ColumnInfo {
            name: "country".into(),
            data_type: "Utf8".into(),
        },
    ]
}

/// Facts for a plain local tab, so a test only states what it varies.
fn facts(table: &str, dialect: &str, related: &str) -> AskSqlFacts {
    AskSqlFacts {
        table_name: table.to_string(),
        dialect: dialect.to_string(),
        columns: cols(),
        row_count: Some(42),
        related: related.to_string(),
        ..Default::default()
    }
}

#[test]
fn parses_a_well_formed_reply() {
    let reply = r#"{"sql":"SELECT country FROM data"}"#;
    assert_eq!(parse_reply(reply).unwrap(), "SELECT country FROM data");
}

/// Models wrap JSON in prose and fences whatever the prompt says.
#[test]
fn tolerates_fenced_and_chatty_replies() {
    let reply = "Sure!\n```json\n{\"sql\":\"SELECT 1 FROM data\"}\n```";
    assert_eq!(parse_reply(reply).unwrap(), "SELECT 1 FROM data");
}

#[test]
fn accepts_a_with_clause() {
    let reply = r#"{"sql":"WITH t AS (SELECT 1) SELECT * FROM t"}"#;
    assert!(parse_reply(reply).is_ok());
}

#[test]
fn allows_one_trailing_semicolon() {
    let reply = r#"{"sql":"SELECT 1 FROM data;"}"#;
    assert_eq!(parse_reply(reply).unwrap(), "SELECT 1 FROM data;");
}

/// A semicolon inside a quoted literal is data, not a statement break.
#[test]
fn allows_a_semicolon_inside_a_string_literal() {
    let reply = r#"{"sql":"SELECT * FROM data WHERE note = 'a;b'"}"#;
    assert!(parse_reply(reply).is_ok());
}

#[test]
fn rejects_a_second_statement() {
    let reply = r#"{"sql":"SELECT 1 FROM data; DROP TABLE data"}"#;
    let err = parse_reply(reply).unwrap_err();
    assert!(!err.is_empty());
}

#[test]
fn rejects_a_non_select_verb() {
    for sql in [
        "DELETE FROM data",
        "UPDATE data SET a = 1",
        "INSERT INTO data VALUES (1)",
        "DROP TABLE data",
    ] {
        let reply = format!(r#"{{"sql":"{sql}"}}"#);
        assert!(parse_reply(&reply).is_err(), "accepted: {sql}");
    }
}

#[test]
fn rejects_missing_or_empty_sql() {
    assert!(parse_reply(r#"{"query":"SELECT 1"}"#).is_err());
    assert!(parse_reply(r#"{"sql":""}"#).is_err());
    assert!(parse_reply(r#"{"sql":"   "}"#).is_err());
}

#[test]
fn rejects_a_reply_without_a_query() {
    for reply in [
        "not a query at all",
        "",
        "{not json}",
        "With the columns you have, this cannot be answered.",
        "From what I can see there is no such column.",
    ] {
        assert!(parse_reply(reply).is_err(), "accepted: {reply}");
    }
}

/// The user reads why there is no query, instead of "no JSON".
#[test]
fn a_reply_without_a_query_is_quoted_in_the_error() {
    let err = parse_reply("Which table\ndo you mean?").unwrap_err();
    assert!(err.contains("Which table do you mean?"), "{err}");
}

/// The reported case: a query over several lines. Inside JSON, where the
/// prompt used to want it, one line break made the reply unreadable.
#[test]
fn a_query_over_several_lines_comes_out_of_its_block() {
    let sql = "SELECT 1 AS n, 'one' AS name\nUNION ALL\nSELECT 2, 'two; too'\nUNION ALL\n\
               SELECT 3, 'it''s three'";
    for reply in [
        format!("```sql\n{sql}\n```"),
        format!("Here it is:\n\n```\n{sql}\n```\nHope that helps."),
        format!("  ~~~sql\n{sql}\n  ~~~"),
        format!("```sql\n{sql}"),
        sql.to_string(),
    ] {
        assert_eq!(parse_reply(&reply).unwrap(), sql, "{reply}");
    }
}

#[test]
fn a_comment_or_a_bracket_in_front_does_not_hide_the_query() {
    for sql in [
        "-- the first; it's a try\nSELECT 1",
        "/* both; */ (SELECT 1) UNION ALL (SELECT 2)",
        "VALUES (1), (2)",
        "FROM data SELECT country",
    ] {
        assert_eq!(parse_reply(&format!("```sql\n{sql}\n```")).unwrap(), sql);
    }
}

/// None of these may reach the editor, however they are wrapped.
#[test]
fn a_write_is_refused_wherever_it_hides() {
    for sql in [
        "WITH old AS (SELECT 1) DELETE FROM data",
        "WITH gone AS (DELETE FROM data RETURNING *) SELECT * FROM gone",
        "WITH x AS (SELECT 1) UPDATE data SET a = 1",
        "SELECT 1 -- it's\n; DROP TABLE data",
        "SELECT '/*'; DROP TABLE data; --*/",
        "-- note\nDELETE FROM data",
        "MERGE INTO data USING x ON true WHEN MATCHED THEN DELETE",
    ] {
        assert!(
            parse_reply(&format!("```sql\n{sql}\n```")).is_err(),
            "accepted: {sql}"
        );
    }
    // Only the words of the statement count, not what it reads or compares.
    let sql = "SELECT 'delete from data' AS note, \"insert into\" FROM data";
    assert_eq!(parse_reply(&format!("```sql\n{sql}\n```")).unwrap(), sql);
}

#[test]
fn splice_inserts_at_the_index() {
    assert_eq!(splice_at("AB", 1, "X"), "A\nX\nB");
}

#[test]
fn splice_past_the_end_appends() {
    assert_eq!(splice_at("AB", 99, "X"), "AB\nX");
}

#[test]
fn splice_into_empty_text_is_the_insert_alone() {
    assert_eq!(splice_at("", 0, "SELECT 1"), "SELECT 1");
}

/// Existing whitespace is not doubled.
#[test]
fn splice_does_not_add_a_second_newline() {
    assert_eq!(splice_at("A\n", 2, "X"), "A\nX");
}

#[test]
fn prompt_names_the_columns_types_table_and_dialect() {
    let p = build_prompt(&facts("data", "DuckDB", ""));
    assert!(p.contains("amount (Int64)"), "{p}");
    assert!(p.contains("country (Utf8)"), "{p}");
    assert!(p.contains("data"), "{p}");
    assert!(p.contains("DuckDB"), "{p}");
    assert!(p.contains("42 rows"), "{p}");
    assert!(!p.contains("Today"), "{p}");
    assert!(!p.contains("editor holds"), "{p}");
}

/// A model that had a table named the columns of "three numbers and their
/// names" after it (`amount`, `country`), because it was told to use only the
/// listed ones. And UNION ALL is one statement.
#[test]
fn data_of_its_own_is_not_squeezed_into_the_table() {
    for related in ["", "related"] {
        let p = build_prompt(&facts("data", "DuckDB", related));
        assert!(p.contains("leave every table out"), "{p}");
        assert!(p.contains("UNION ALL"), "{p}");
        assert!(p.contains("For data in the tables above"), "{p}");
    }
}

#[test]
fn the_editor_the_previous_question_and_the_date_go_along() {
    let mut f = facts("data", "DuckDB", "");
    f.editor = "SELECT country FROM data".into();
    f.today = "2026-11-24".into();
    let p = build_prompt(&f);
    assert!(p.contains("```sql\nSELECT country FROM data\n```"), "{p}");
    assert!(p.contains("Today is 2026-11-24."), "{p}");
    assert!(!p.contains("It answered"), "{p}");
    f.previous = Some("the countries".into());
    assert!(build_prompt(&f).contains("It answered the question \"the countries\""));
    // A dump pasted into the editor does not.
    f.editor = "x".repeat(MAX_EDITOR_CHARS + 1);
    assert!(!build_prompt(&f).contains("editor holds"));
}

#[test]
fn example_values_stand_beside_their_column() {
    let mut f = facts("data", "DuckDB", "");
    f.samples = vec![vec![], vec!["DE".into(), "FR".into()]];
    let p = build_prompt(&f);
    assert!(p.contains("- amount (Int64)\n"), "{p}");
    assert!(
        p.contains("- country (Utf8), for example \"DE\", \"FR\""),
        "{p}"
    );
}

/// Answers one reply after the other and keeps what it was asked.
struct Script {
    replies: std::sync::Mutex<Vec<&'static str>>,
    asked: std::sync::Mutex<Vec<Vec<Message>>>,
}

impl super::super::providers::ChatProvider for Script {
    fn name(&self) -> &'static str {
        "script"
    }
    fn stream_turn(
        &self,
        _: &super::super::providers::ProviderConfig,
        _: &str,
        messages: &[Message],
        _: &[super::super::types::ToolDef],
        _: &std::sync::atomic::AtomicBool,
        sink: &mut dyn FnMut(super::super::types::ChatEvent),
    ) -> Result<(), String> {
        self.asked.lock().unwrap().push(messages.to_vec());
        sink(super::super::types::ChatEvent::TextDelta(
            self.replies.lock().unwrap().remove(0).to_string(),
        ));
        Ok(())
    }
}

/// Ask with scripted replies, checked against the columns of [`cols`].
fn scripted(replies: &[&'static str]) -> (Result<Answer, String>, Vec<Vec<Message>>) {
    let provider = Script {
        replies: std::sync::Mutex::new(replies.to_vec()),
        asked: Default::default(),
    };
    let cfg = live_cfg("");
    let answer = ask(
        &Asker {
            provider: &provider,
            cfg: &cfg,
            cancel: &std::sync::atomic::AtomicBool::new(false),
        },
        "system",
        "amount per country",
        octa::db::QueryLanguage::Sql,
        &|sql| octa::sql::SqlWorkspace::check_query(&cols(), &[], sql),
        &mut (0, 0),
    );
    (answer, provider.asked.into_inner().unwrap())
}

#[test]
fn a_query_duckdb_accepts_is_asked_for_once() {
    let (answer, asked) =
        scripted(&["```sql\nSELECT country, sum(amount) FROM data GROUP BY 1\n```"]);
    let answer = answer.unwrap();
    assert_eq!(
        answer.sql,
        "SELECT country, sum(amount) FROM data GROUP BY 1"
    );
    assert_eq!(answer.complaint, None);
    assert_eq!(asked.len(), 1);
}

#[test]
fn a_query_duckdb_refuses_is_corrected_once() {
    let (answer, asked) = scripted(&[
        "```sql\nSELECT land FROM data\n```",
        "```sql\nSELECT country FROM data\n```",
    ]);
    let answer = answer.unwrap();
    assert_eq!(answer.sql, "SELECT country FROM data");
    assert_eq!(answer.complaint, None);
    assert_eq!(asked.len(), 2);
    let told = asked[1].last().unwrap().text_preview();
    assert!(told.contains("land"), "the reason is passed on: {told}");
    assert_eq!(asked[1].len(), 3, "question, reply, complaint");
}

#[test]
fn a_query_still_refused_is_handed_over_with_the_reason() {
    let (answer, asked) = scripted(&[
        "```sql\nSELECT land FROM data\n```",
        "```sql\nSELECT nation FROM data\n```",
    ]);
    let answer = answer.unwrap();
    assert_eq!(answer.sql, "SELECT nation FROM data");
    assert!(answer.complaint.unwrap().contains("nation"));
    assert_eq!(asked.len(), 2, "never a third time");
}

#[test]
fn a_correction_that_is_no_query_leaves_the_first_one() {
    let (answer, _) = scripted(&["```sql\nSELECT land FROM data\n```", "I give up."]);
    let answer = answer.unwrap();
    assert_eq!(answer.sql, "SELECT land FROM data");
    assert!(answer.complaint.unwrap().contains("land"));
}

/// The check knows shapes, reads no file and runs nothing.
#[test]
fn the_check_prepares_against_empty_copies_and_never_reaches_out() {
    use octa::sql::SqlWorkspace;
    let other = vec![(
        "other tab".to_string(),
        vec![("id".to_string(), "BIGINT".to_string())],
    )];
    let check = |sql: &str| SqlWorkspace::check_query(&cols(), &other, sql);
    check("SELECT d.country, o.id FROM data d JOIN \"other tab\" o ON o.id = d.amount").unwrap();
    check("SELECT 1 AS n UNION ALL SELECT 2").unwrap();
    assert!(check("SELECT 1 UNION ALL SELECT 2, 3").is_err());
    assert!(check("SELEC 1").is_err());
    let dir = tempfile::tempdir().unwrap();
    let csv = dir.path().join("a.csv");
    std::fs::write(&csv, "x\n1\n").unwrap();
    let err = check(&format!("SELECT * FROM read_csv('{}')", csv.display())).unwrap_err();
    assert!(err.contains("disabled"), "{err}");
    // A shape that cannot be copied says nothing against the query.
    let odd = vec![("t".to_string(), vec![("c".into(), "NO_SUCH_TYPE".into())])];
    SqlWorkspace::check_query(&[], &odd, "SELECT nothing").unwrap();
}

fn col_rows(pairs: &[(&str, &str, &str)]) -> Vec<ColumnRow> {
    pairs
        .iter()
        .map(|(s, t, c)| (s.to_string(), t.to_string(), c.to_string()))
        .collect()
}

fn fk(child: &str, ccol: &str, parent: &str, pcol: &str) -> ForeignKey {
    let (cs, ct) = child.split_once('.').unwrap();
    let (ps, pt) = parent.split_once('.').unwrap();
    ForeignKey {
        child_schema: cs.to_string(),
        child_table: ct.to_string(),
        child_column: ccol.to_string(),
        parent_schema: ps.to_string(),
        parent_table: pt.to_string(),
        parent_column: pcol.to_string(),
        constraint: "c".to_string(),
    }
}

/// A warehouse that declares nothing must leave the prompt exactly as it
/// was: this is what keeps the feature additive.
#[test]
fn no_foreign_keys_means_no_block_and_no_new_rules() {
    assert_eq!(related_tables_block("s.orders", &[], &[]), "");
    let p = build_prompt(&facts("s.orders", "PostgreSQL", ""));
    assert!(p.contains("Refer to the table only as s.orders"), "{p}");
    assert!(!p.contains("Join only"), "{p}");
}

/// Keys are followed in both directions: the parent a table points at and
/// the children that point back at it are both one hop away.
#[test]
fn both_directions_are_neighbours_with_their_columns() {
    let columns = col_rows(&[
        ("s", "customers", "id"),
        ("s", "customers", "name"),
        ("s", "items", "order_id"),
        ("s", "items", "sku"),
        ("s", "elsewhere", "x"),
    ]);
    let fks = [
        fk("s.orders", "customer_id", "s.customers", "id"),
        fk("s.items", "order_id", "s.orders", "id"),
        fk("s.other", "z", "s.elsewhere", "x"),
    ];
    let b = related_tables_block("s.orders", &columns, &fks);
    assert!(b.contains("s.customers columns: id, name"), "{b}");
    assert!(
        b.contains("join: s.orders.customer_id = s.customers.id"),
        "{b}"
    );
    assert!(b.contains("s.items columns: order_id, sku"), "{b}");
    assert!(b.contains("join: s.items.order_id = s.orders.id"), "{b}");
    // A key between two other tables is not this table's business.
    assert!(!b.contains("elsewhere"), "{b}");
}

/// A key pointing at its own table names the join without repeating the
/// column list the prompt already carries.
#[test]
fn a_self_reference_lists_the_join_only() {
    let columns = col_rows(&[("s", "staff", "id"), ("s", "staff", "manager_id")]);
    let fks = [fk("s.staff", "manager_id", "s.staff", "id")];
    let b = related_tables_block("s.staff", &columns, &fks);
    assert!(b.contains("s.staff (this table, joined to itself)"), "{b}");
    assert!(b.contains("join: s.staff.manager_id = s.staff.id"), "{b}");
    assert!(!b.contains("columns:"), "{b}");
}

/// The key query filters on the child's schema, the column query on its
/// own, so a parent living elsewhere comes back nameless. It still names a
/// real join, so it is kept, but never with an empty column list.
#[test]
fn a_neighbour_whose_columns_were_not_read_says_so() {
    let b = related_tables_block(
        "s.orders",
        &col_rows(&[("s", "orders", "country_id")]),
        &[fk("s.orders", "country_id", "ref.countries", "id")],
    );
    assert!(b.contains("ref.countries (columns not read)"), "{b}");
    assert!(!b.contains("columns: \n"), "{b}");
    assert!(
        b.contains("join: s.orders.country_id = ref.countries.id"),
        "{b}"
    );
}

#[test]
fn the_table_and_column_caps_hold_and_say_so() {
    let mut columns = Vec::new();
    let mut fks = Vec::new();
    for t in 0..MAX_RELATED_TABLES + 3 {
        let name = format!("s.t{t:02}");
        fks.push(fk("s.orders", "k", &name, "id"));
        for c in 0..MAX_RELATED_COLUMNS + 5 {
            columns.push(("s".to_string(), format!("t{t:02}"), format!("c{c:02}")));
        }
    }
    let b = related_tables_block("s.orders", &columns, &fks);
    assert_eq!(b.matches("columns:").count(), MAX_RELATED_TABLES, "{b}");
    assert!(
        b.contains("(3 further related tables are not listed.)"),
        "{b}"
    );
    assert!(b.contains("(+5 more)"), "{b}");
}

/// With neighbours the prompt gains them plus the rules that keep the
/// model from inventing a join or double counting through one.
#[test]
fn prompt_carries_the_related_block_and_its_rules() {
    let related = related_tables_block(
        "s.orders",
        &col_rows(&[("s", "customers", "id")]),
        &[fk("s.orders", "customer_id", "s.customers", "id")],
    );
    let p = build_prompt(&facts("s.orders", "PostgreSQL", &related));
    assert!(p.contains("s.customers columns: id"), "{p}");
    assert!(p.contains("Join only on a listed key pair"), "{p}");
    assert!(p.contains("A join can multiply rows"), "{p}");
    assert!(!p.contains("Refer to the table only as"), "{p}");
}

#[test]
fn workspace_tables_are_described_and_replace_the_single_table_rule() {
    let ws = workspace_block(&[(
        "wh.public.orders".to_string(),
        vec![
            ("id".to_string(), "BIGINT".to_string()),
            ("total".to_string(), "DOUBLE".to_string()),
        ],
    )]);
    let mut f = facts("data", "DuckDB", "");
    f.workspace = ws;
    let p = build_prompt(&f);
    assert!(p.contains("wh.public.orders"), "{p}");
    assert!(p.contains("total (DOUBLE)"), "{p}");
    assert!(p.contains("Do not invent tables or columns"), "{p}");
    assert!(!p.contains("Refer to the table only as"), "{p}");
}

/// The tab that exists only to attach a server has no table of its own.
/// The prompt must still be answerable, and must not name a `data` that
/// was never registered.
#[test]
fn a_tab_with_no_table_of_its_own_still_gets_a_usable_prompt() {
    let f = AskSqlFacts {
        table_name: "data".to_string(),
        dialect: "DuckDB".to_string(),
        columns: Vec::new(),
        row_count: None,
        related: String::new(),
        workspace: workspace_block(&[(
            "pg.public.users".to_string(),
            vec![("email".to_string(), "VARCHAR".to_string())],
        )]),
        ..Default::default()
    };
    let p = build_prompt(&f);
    assert!(p.contains("pg.public.users"), "{p}");
    assert!(!p.contains("The table is named"), "{p}");
    assert!(p.contains("DuckDB"), "{p}");
}

/// An unknown row count is omitted rather than guessed: a live database
/// tab holds one page, and stating a page size as the table size is a lie
/// the model has no way to detect.
#[test]
fn an_unknown_row_count_is_left_out_of_the_prompt() {
    let mut f = facts("s.orders", "PostgreSQL", "");
    f.row_count = None;
    let p = build_prompt(&f);
    assert!(!p.contains(" rows"), "{p}");
    assert!(
        p.contains("The table is named s.orders and has these columns"),
        "{p}"
    );
}

#[test]
fn an_empty_workspace_leaves_the_prompt_exactly_as_it_was() {
    assert_eq!(workspace_block(&[]), "");
}

#[test]
fn a_table_counts_as_named_only_as_a_whole_word() {
    assert!(names_table("biggest Orders this year", "orders"));
    assert!(names_table("sum total in orders.", "public.orders"));
    assert!(names_table("sum total in orders", "pg.public.orders"));
    assert!(!names_table("biggest order this year", "orders"));
    assert!(
        !names_table("how many users", "s"),
        "not every letter is a table"
    );
    assert!(
        !names_table("the public schema", "public.orders"),
        "not its schema"
    );
}

/// The report: with no table chosen, the model was handed the connection's tables
/// and told to use only those, so it picked one.
#[test]
fn a_question_naming_no_table_gets_none_of_the_servers_tables() {
    let columns = col_rows(&[
        ("public", "users", "email"),
        ("public", "invoices", "total"),
    ]);
    let question = "the first 10 square numbers";
    let workspace = server_tables_block(None, &columns, &[], question);
    assert_eq!(workspace, "");

    let f = AskSqlFacts {
        table_name: String::new(),
        dialect: "PostgreSQL".to_string(),
        columns: Vec::new(),
        row_count: None,
        related: String::new(),
        workspace,
        ..Default::default()
    };
    assert!(f.no_schema());
    let p = build_prompt(&f);
    assert!(p.contains("PostgreSQL"), "the server's dialect still: {p}");
    assert!(p.contains("placeholder"), "{p}");
    for table in ["public.", "users", "invoices"] {
        assert!(!p.contains(table), "{table} in {p}");
    }
}

#[test]
fn server_block_lists_only_the_tables_the_question_names() {
    let mut columns = Vec::new();
    for t in 0..MAX_WORKSPACE_TABLES + 3 {
        columns.push(("s".to_string(), format!("t{t:02}"), "id".to_string()));
    }
    columns.push(("s".to_string(), "orders".to_string(), "total".to_string()));
    let b = server_tables_block(None, &columns, &[], "biggest Orders this year");
    assert!(b.contains("- s.orders\n  - total\n"), "{b}");
    assert!(!b.contains("t00"), "{b}");
}

#[test]
fn server_block_caps_named_tables_and_says_so() {
    let columns: Vec<_> = (0..MAX_WORKSPACE_TABLES + 2)
        .map(|i| {
            (
                format!("s{i:02}"),
                "orders".to_string(),
                "total".to_string(),
            )
        })
        .collect();
    let b = server_tables_block(None, &columns, &[], "orders");
    assert!(b.contains("- s00.orders"), "{b}");
    assert!(
        !b.contains(&format!("s{:02}.orders", MAX_WORKSPACE_TABLES)),
        "{b}"
    );
    assert!(b.contains("... and 2 more tables"), "{b}");
}

#[test]
fn server_block_qualifies_with_the_catalog_and_lists_declared_joins() {
    let columns = col_rows(&[
        ("s", "orders", "customer_id"),
        ("s", "customers", "id"),
        ("s", "refunds", "order_id"),
    ]);
    let fks = [
        fk("s.orders", "customer_id", "s.customers", "id"),
        fk("s.refunds", "order_id", "s.orders", "id"),
    ];
    let b = server_tables_block(Some("main"), &columns, &fks, "orders per customers");
    assert!(b.contains("- main.s.orders"), "{b}");
    assert!(
        b.contains("join: main.s.orders.customer_id = main.s.customers.id"),
        "{b}"
    );
    assert!(!b.contains("refunds"), "not named, so not chosen: {b}");
}

#[test]
fn server_block_is_empty_without_tables() {
    assert_eq!(server_tables_block(None, &[], &[], "x"), "");
}

/// Fed through `workspace`, the block brings the "only these tables" rules
/// and no single-table sentence about a table the tab does not have.
#[test]
fn server_block_in_the_prompt_uses_the_workspace_rules() {
    let f = AskSqlFacts {
        table_name: String::new(),
        dialect: "PostgreSQL".to_string(),
        columns: Vec::new(),
        row_count: None,
        related: String::new(),
        workspace: server_tables_block(
            None,
            &col_rows(&[("public", "users", "email")]),
            &[],
            "how many users",
        ),
        ..Default::default()
    };
    let p = build_prompt(&f);
    assert!(p.contains("PostgreSQL"), "{p}");
    assert!(p.contains("- public.users"), "{p}");
    assert!(p.contains("Do not invent tables or columns"), "{p}");
    assert!(!p.contains("The table is named"), "{p}");
}

#[test]
fn with_nothing_open_the_prompt_asks_for_a_standalone_query() {
    let facts = AskSqlFacts {
        table_name: "data".into(),
        dialect: "DuckDB".into(),
        columns: Vec::new(),
        row_count: None,
        ..Default::default()
    };
    let p = build_prompt(&facts);
    assert!(p.contains("No table is open"), "{p}");
    assert!(p.contains("VALUES"), "{p}");
    assert!(p.contains("generate_series"), "{p}");
    assert!(!p.contains("Use only the column names listed above"), "{p}");
    assert!(!p.contains("named data"), "{p}");
}

/// What the real programs make of a question with and without a table. Run it
/// by hand: `OCTA_TEST_CLAUDE_CLI=1 OCTA_TEST_CODEX_CLI=1 cargo test --bin octa
/// live_ask -- --ignored --nocapture`.
#[test]
#[ignore = "needs signed-in programs and spends plan allowance"]
fn live_ask_with_and_without_a_table() {
    use super::super::providers::{ChatProvider, claude_cli::ClaudeCli, codex_cli::CodexCli};
    let programs: [(&str, &dyn ChatProvider, &str); 2] = [
        ("OCTA_TEST_CLAUDE_CLI", &ClaudeCli, "claude-haiku-5-5"),
        ("OCTA_TEST_CODEX_CLI", &CodexCli, "gpt-6-luna"),
    ];
    let question = "three rows with the numbers 1, 2 and 3 and their names, built with union all";
    let mut none = facts("data", "DuckDB", "");
    none.columns.clear();
    let mut with = facts("data", "DuckDB", "");
    with.workspace = workspace_block(&[(
        "data".into(),
        vec![
            ("amount".into(), "BIGINT".into()),
            ("country".into(), "VARCHAR".into()),
        ],
    )]);
    for (var, provider, model) in programs {
        if std::env::var(var).is_err() {
            println!("skipped: {var}");
            continue;
        }
        for (name, f) in [("no table", &none), ("table", &with)] {
            let started = std::time::Instant::now();
            let answer = ask(
                &Asker {
                    provider,
                    cfg: &live_cfg(model),
                    cancel: &std::sync::atomic::AtomicBool::new(false),
                },
                &build_prompt(f),
                question,
                octa::db::QueryLanguage::Sql,
                &|sql| octa::sql::SqlWorkspace::check_query(&f.columns, &[], sql),
                &mut (0, 0),
            );
            println!(
                "=== {model}, {name}, {:.1}s\n{answer:?}",
                started.elapsed().as_secs_f32()
            );
            let answer = answer.unwrap();
            let sql = answer.sql.to_lowercase();
            assert_eq!(answer.complaint, None);
            assert!(sql.contains("union all"), "{sql}");
            assert!(!sql.contains("country"), "not the table's columns: {sql}");
        }
    }
}

fn live_cfg(model: &str) -> super::super::providers::ProviderConfig {
    super::super::providers::ProviderConfig {
        model: model.into(),
        base_url: None,
        api_key: String::new(),
        temperature: None,
        max_tokens: None,
        reasoning: None,
        verbosity: None,
        pro_mode: false,
    }
}

#[test]
fn a_mongodb_reply_is_read_from_its_block_or_alone() {
    let block = "Here you go:\n```javascript\ndb.orders.find({ a: 1 })\n```";
    assert_eq!(
        parse_mongo_reply(block).unwrap(),
        "db.orders.find({ a: 1 })"
    );
    assert_eq!(
        parse_mongo_reply("  db.getSiblingDB(\"x\").y.countDocuments()\n").unwrap(),
        "db.getSiblingDB(\"x\").y.countDocuments()"
    );
    // SQL is no answer for a MongoDB target, and the model's words are quoted.
    let err = parse_mongo_reply("```sql\nSELECT 1\n```").unwrap_err();
    assert!(err.contains("SELECT 1"), "{err}");
}

#[test]
fn the_mongodb_prompt_asks_for_one_read_and_names_only_the_known_collection() {
    let mut f = facts("db.orders", "MongoDB", "");
    f.language = QueryLanguage::MongoShell;
    f.editor = "db.orders.find()".into();
    let p = build_prompt(&f);
    assert!(
        p.contains("one MongoDB query, written as in mongosh"),
        "{p}"
    );
    assert!(p.contains("The collection is db.orders"), "{p}");
    assert!(p.contains("```javascript\ndb.orders.find()\n```"), "{p}");
    assert!(p.contains("Never a method that writes"), "{p}");
    assert!(!p.contains("SELECT"), "{p}");

    let none = AskSqlFacts {
        language: QueryLanguage::MongoShell,
        ..Default::default()
    };
    assert!(build_prompt(&none).contains("placeholder names (db.orders"));

    let listed = AskSqlFacts {
        language: QueryLanguage::MongoShell,
        workspace: collections_block(&[(
            "db.orders".into(),
            vec![("total".into(), "Float64".into())],
        )]),
        ..Default::default()
    };
    let p = build_prompt(&listed);
    assert!(
        p.contains("These collections can be queried:\n- db.orders\n  - total (Float64)"),
        "{p}"
    );
    assert!(p.contains("Use only the collections listed above"), "{p}");
}
