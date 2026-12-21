//! Format SQL lays a query out and changes nothing else. DuckDB's own parser
//! is the judge: the tree it reads before and after must be the same.

use octa::sql::format::{CommaStyle, FormatDialect, KeywordCase, SqlFormatOptions, format_sql};

const QUERIES: &[&str] = &[
    "select a, b from t where a - -1 > 2 and b = 'it''s  two  spaces' -- note, with a comma\n order by 1",
    "select a/b, a//b, a%b, a**2, a^2, a||b, a!=b, a<>b, a<=b, a>=b from t",
    "select a::int, cast(b as decimal(10,2)), .5, 1e-5, 1.5E+3, 1_000, 0x1F from t",
    "select '--no comment', '/* none */', 'a,b', ';', 'line\nbreak', 'tab\t' from t",
    "select \"Order\", \"a b\", \"x\"\"y\", t.\"Mixed Case\" from \"My Schema\".\"T\" as t",
    "select * exclude (a) replace (b+1 as b) from t",
    "select columns('a.*') from t",
    "select [1,2,3][1], a[1:2], {'k': 1, 'v': [2]}, map {'a': 1} from t",
    "select list_transform([1,2], lambda x: x+1), list_filter(l, lambda x: x > 1) from t",
    "select j->'a', j->>'b', j->'$.c[0]' from t",
    "select sum(x) filter (where x > 0) over (partition by a, b order by c rows between 2 preceding and current row) from t",
    "select row_number() over w from t window w as (partition by a order by b desc nulls last)",
    "select a, count(*) from t group by all having count(*) > 1 qualify row_number() over (order by a) = 1",
    "select case when a then 1 when b then 2 else 3 end, case x when 1 then 'a' end from t",
    "with a as (select 1 as x), b as materialized (select * from a) select * from b join a using (x)",
    "with recursive r(n) as (select 1 union all select n+1 from r where n < 5) select * from r",
    "select * from a left join b on a.id = b.id and a.x between 1 and 2 cross join c",
    "select * from a asof join b on a.t >= b.t anti join c using (k)",
    "select * from a, lateral (select a.x + 1 as y) l, unnest([1,2]) u(v)",
    "select 1 union all select 2 except select 3 intersect select 4 order by 1 limit 10 offset 5",
    "select x is not distinct from y, x is null, not x, x not in (1,2), x not like 'a%' escape '\\' from t",
    "select a ~ '^x', a !~ 'y', a ~~ 'z', a similar to 'q+', a ilike '%W%' from t",
    "select interval 1 day, interval '2 hours', date '2024-01-01' + 1, timestamp '2024-01-01 10:00:00' from t",
    "select $$dollar 'quoted' -- text$$, $tag$a, b$tag$, e'esc\\n' from t",
    "select exists(select 1 from b where b.id = t.id), (select max(x) from b) from t",
    "select a as \"select\", b as \"From\" from t -- last line",
    "/* head, one */ select /* in, two */ a /* three */, b from t",
    "select extract(year from d), substring(s from 2 for 3), trim(both ' ' from s), position('a' in s) from t",
    "select * from 'file.parquet' where x = 'ü€中' or y = ''",
    "select * from read_csv('a.csv', delim=';', header=true) tablesample 10%",
    "select $1, $2 from t",
    "select $name, $status from t",
    "select ?, 'C:\\' from t",
    "select -.5, -1.5E3, 1e3+1, l[1:2], -- no, 'comment\n 1_0.5 from t",
    "values (1,'a'),(2,null)",
    "from t select a where b",
    "select a, from t",
    "select 'one,\n  two' as x, /* three,\nfour */ b, -- five, /* six */\nc from t",
    "select x as date, y as value, z as name, year, month, key, type, count from t",
];

fn tree(conn: &duckdb::Connection, sql: &str) -> Result<String, String> {
    let tree: String = conn
        .query_row(
            "SELECT json_serialize_sql(CAST(? AS VARCHAR))",
            [sql],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    // Where a word stands may change, what it says may not.
    let mut value: serde_json::Value = serde_json::from_str(&tree).unwrap();
    fn strip(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(map) => {
                map.remove("query_location");
                map.remove("query_location_length");
                map.values_mut().for_each(strip);
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    if value["error"] == true {
        return Err(value["error_message"].to_string());
    }
    strip(&mut value);
    Ok(value.to_string())
}

#[test]
fn a_formatted_query_means_the_same() {
    let conn = duckdb::Connection::open_in_memory().unwrap();
    let base = SqlFormatOptions::default();
    let styles = [
        base.clone(),
        SqlFormatOptions {
            keyword_case: KeywordCase::AsWritten,
            ..base.clone()
        },
        SqlFormatOptions {
            keyword_case: KeywordCase::Lower,
            commas: CommaStyle::Leading,
            joins_top_level: true,
            ..base.clone()
        },
        SqlFormatOptions {
            inline_width: 0,
            bracket_width: 0,
            commas: CommaStyle::Leading,
            ..base.clone()
        },
        SqlFormatOptions {
            one_line: true,
            ..base.clone()
        },
        SqlFormatOptions {
            final_semicolon: true,
            ..base
        },
    ];
    let mut wrong = Vec::new();
    for sql in QUERIES {
        let before = match tree(&conn, sql) {
            Ok(t) => t,
            Err(e) => {
                wrong.push(format!("DuckDB does not read: {sql}\n  {e}"));
                continue;
            }
        };
        for (i, style) in styles.iter().enumerate() {
            let out = format_sql(sql, style, FormatDialect::Postgres);
            match tree(&conn, &out) {
                Ok(after) if after == before => {}
                Ok(after) if after.to_lowercase() == before.to_lowercase() => {
                    wrong.push(format!(
                        "style {i} changed the case of a name:\n{sql}\n{out}"
                    ));
                }
                Ok(_) => wrong.push(format!("style {i} changed:\n{sql}\n{out}")),
                Err(e) => wrong.push(format!("style {i} broke ({e}):\n{sql}\n{out}")),
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{}\n\n{}",
        wrong.len(),
        wrong.join("\n\n")
    );
}
