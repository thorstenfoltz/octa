use super::*;
use mongodb::bson::{Bson, doc, oid::ObjectId};

fn ok(text: &str) -> ShellQuery {
    parse(text).unwrap_or_else(|e| panic!("{}: {}", text, e.located(text)))
}

fn err(text: &str) -> String {
    match parse(text) {
        Ok(q) => panic!("{text} read as {q:?}"),
        Err(e) => e.message,
    }
}

#[test]
fn a_find_with_its_cursor_methods_becomes_one_find() {
    let q = ok(
        r#"db.orders.find({ status: "A", total: { $gt: 10.5 } }, { _id: 0, name: 1 })
        .sort({ total: -1 }).skip(5).limit(10).toArray();"#,
    );
    assert_eq!(q.db, None);
    assert_eq!(q.coll, "orders");
    assert_eq!(
        q.op,
        Op::Find {
            filter: doc! { "status": "A", "total": { "$gt": 10.5 } },
            projection: Some(doc! { "_id": 0, "name": 1 }),
            sort: Some(doc! { "total": -1 }),
            skip: 5,
            limit: Some(10),
        }
    );
    // `limit(0)` is no limit, as in the shell; findOne is a find of one.
    assert!(matches!(
        ok("db.o.find().limit(0)").op,
        Op::Find { limit: None, .. }
    ));
    assert!(matches!(
        ok("db.o.findOne()").op,
        Op::Find { limit: Some(1), .. }
    ));
}

#[test]
fn collections_are_named_every_way_the_shell_names_them() {
    assert_eq!(ok("db.system.views.find()").coll, "system.views");
    assert_eq!(ok(r#"db["my orders"].find()"#).coll, "my orders");
    let q = ok(r#"db.getSiblingDB("shop").getCollection("2026-orders").countDocuments()"#);
    assert_eq!(
        (q.db.as_deref(), q.coll.as_str()),
        (Some("shop"), "2026-orders")
    );
    assert_eq!(q.op, Op::Count { filter: doc! {} });
}

#[test]
fn shell_values_become_the_bson_the_shell_sends() {
    let q = ok(r#"db.c.find({
        // comments and trailing commas are fine
        'quoted key': 'it\'s', n: 7, big: 5000000000, f: -.5, e: 1e3,
        id: ObjectId("65a1b2c3d4e5f60718293a4b"),
        at: ISODate("2026-01-31T10:00:00Z"), day: new Date("2026-01-31"),
        long: NumberLong("9007199254740993"), dec: NumberDecimal("0.10"),
        name: /^ann/i, none: null, yes: true, list: [1, "two", ],
        /* block */ inf: -Infinity,
    })"#);
    let Op::Find { filter, .. } = q.op else {
        panic!()
    };
    assert_eq!(filter.get_str("quoted key").unwrap(), "it's");
    assert_eq!(filter.get("n"), Some(&Bson::Int32(7)));
    assert_eq!(filter.get("big"), Some(&Bson::Int64(5_000_000_000)));
    assert_eq!(filter.get("f"), Some(&Bson::Double(-0.5)));
    assert_eq!(filter.get("e"), Some(&Bson::Double(1000.0)));
    assert_eq!(
        filter.get("id"),
        Some(&Bson::ObjectId(
            ObjectId::parse_str("65a1b2c3d4e5f60718293a4b").unwrap()
        ))
    );
    let millis = |k: &str| filter.get_datetime(k).unwrap().timestamp_millis();
    assert_eq!(millis("at"), 1_769_853_600_000);
    assert_eq!(
        millis("day"),
        1_769_817_600_000,
        "a day without a time is midnight UTC"
    );
    assert_eq!(
        filter.get("long"),
        Some(&Bson::Int64(9_007_199_254_740_993))
    );
    assert_eq!(filter.get("dec").unwrap().to_string(), "0.10");
    let Some(Bson::RegularExpression(r)) = filter.get("name") else {
        panic!()
    };
    assert_eq!((r.pattern.as_str(), r.options.as_str()), ("^ann", "i"));
    assert_eq!(filter.get("none"), Some(&Bson::Null));
    assert_eq!(
        filter.get("list"),
        Some(&Bson::Array(vec![Bson::Int32(1), "two".into()]))
    );
    assert_eq!(filter.get("inf"), Some(&Bson::Double(f64::NEG_INFINITY)));
}

#[test]
fn a_slash_inside_a_regular_expression_class_does_not_end_it() {
    let Op::Find { filter, .. } = ok(r#"db.c.find({ p: /a[/]b\/c/ })"#).op else {
        panic!()
    };
    let Some(Bson::RegularExpression(r)) = filter.get("p") else {
        panic!()
    };
    assert_eq!(r.pattern.as_str(), r"a[/]b\/c");
}

#[test]
fn aggregate_takes_a_pipeline_or_its_stages() {
    let piped = ok(
        r#"db.o.aggregate([{ $match: { s: "A" } }, { $group: { _id: "$c", n: { $sum: 1 } } }], { allowDiskUse: true })"#,
    );
    let spread = ok(
        r#"db.o.aggregate({ $match: { s: "A" } }, { $group: { _id: "$c", n: { $sum: 1 } } }).allowDiskUse()"#,
    );
    let want = vec![
        doc! { "$match": { "s": "A" } },
        doc! { "$group": { "_id": "$c", "n": { "$sum": 1 } } },
    ];
    for q in [piped, spread] {
        assert_eq!(
            q.op,
            Op::Aggregate {
                pipeline: want.clone(),
                allow_disk_use: Some(true),
            }
        );
    }
}

#[test]
fn distinct_and_the_counts_read_their_arguments() {
    assert_eq!(
        ok(r#"db.o.distinct("status", { total: { $gt: 0 } })"#).op,
        Op::Distinct {
            field: "status".into(),
            filter: doc! { "total": { "$gt": 0 } },
        }
    );
    assert_eq!(ok("db.o.estimatedDocumentCount()").op, Op::EstimatedCount);
    assert_eq!(
        ok("db.o.find({ a: 1 }).count()").op,
        Op::Count {
            filter: doc! { "a": 1 }
        }
    );
}

#[test]
fn writes_are_refused_by_name_before_anything_is_sent() {
    assert!(err(r#"db.o.deleteMany({})"#).starts_with("deleteMany changes data"));
    assert!(err(r#"db.o.insertOne({ a: 1 })"#).starts_with("insertOne changes data"));
    for stage in ["$out", "$merge"] {
        let text = format!(r#"db.o.aggregate([{{ $match: {{}} }}, {{ {stage}: "copy" }}])"#);
        assert!(err(&text).contains(&format!("{stage} writes a collection")));
    }
}

#[test]
fn what_cannot_be_read_says_where() {
    assert!(err("SELECT * FROM orders").contains("written as in mongosh"));
    assert!(err("db.o.frobnicate()").contains("does not know the method frobnicate"));
    assert!(err("db.o.find({ a: 1 }) db.o.find()").contains("one query at a time"));
    assert!(err("db.o.aggregate([]).sort({ a: 1 })").contains("cannot add sort()"));
    assert!(err(r#"db.o.find({ a: "open })"#).contains("no closing quote"));
    assert!(err("db.o.find({ a: Foo })").contains("Text goes in quotes"));
    let text = "db.o.find({\n  a: 1\n  b: 2 })";
    let e = parse(text).unwrap_err();
    assert_eq!(
        e.located(text),
        "Expected a comma or a closing } (line 3, column 3)"
    );
}

#[test]
fn format_lays_a_pipeline_out_one_stage_a_line() {
    let got = format(
        r#"db.orders.aggregate([{$match:{status:"A"}},{$group:{_id:"$customer",spent:{$sum:"$total"}}},{$sort:{spent:-1}},{$limit:3}])"#,
        "  ",
    )
    .unwrap();
    assert_eq!(
        got,
        r#"db.orders.aggregate([
  { $match: { status: "A" } },
  { $group: { _id: "$customer", spent: { $sum: "$total" } } },
  { $sort: { spent: -1 } },
  { $limit: 3 }
])"#
    );
    assert!(parse(&got).is_ok(), "the layout still reads");
    assert_eq!(
        format(&got, "  ").as_deref(),
        Some(got.as_str()),
        "a second pass changes nothing"
    );
}

#[test]
fn format_keeps_short_queries_strings_regexes_and_comments_as_written() {
    assert_eq!(
        format(
            "db.orders.find( {status : 'A',name: /a, b{2}/i} ).sort({total:-1}).limit(10)",
            "  "
        )
        .unwrap(),
        "db.orders.find({ status: 'A', name: /a, b{2}/i }).sort({ total: -1 }).limit(10)"
    );
    let commented = "// per customer\ndb.orders.find({\n  status: \"A\", // open ones\n  total: { $gt: 100 }\n})";
    assert_eq!(format(commented, "  ").unwrap(), commented);
    assert!(parse(commented).is_ok());
}

#[test]
fn format_keeps_two_queries_apart_and_a_chain_together() {
    assert_eq!(
        format("db.a.find()\n\n\ndb.b\n  .find({})\n  .limit(1)\n", "    ").unwrap(),
        "db.a.find()\n\ndb.b.find({}).limit(1)\n"
    );
}

#[test]
fn format_leaves_unpaired_text_alone() {
    assert_eq!(format("db.orders.find({ a: 1", "  "), None);
    assert_eq!(format("db.orders.find({ a: \"open })", "  "), None);
    assert_eq!(format("db.orders.find({ a: 1 }))", "  "), None);
}

#[test]
fn collection_ref_spells_the_name_as_a_query_does() {
    assert_eq!(collection_ref("shop", "orders", "shop"), "db.orders");
    assert_eq!(
        collection_ref("crm", "orders", "shop"),
        r#"db.getSiblingDB("crm").orders"#
    );
    assert_eq!(
        collection_ref("shop", "order-items", "shop"),
        r#"db.getCollection("order-items")"#
    );
    let q = parse(&format!("{}.find()", collection_ref("crm", "a.b", ""))).unwrap();
    assert_eq!((q.db.as_deref(), q.coll.as_str()), (Some("crm"), "a.b"));
}

#[test]
fn check_and_first_problem_name_where_a_query_stops_reading() {
    assert_eq!(check("db.orders.find({ a: 1 })"), Ok(()));
    let err = check("db.orders.deleteMany({})").unwrap_err();
    assert!(
        err.contains("deleteMany") && err.contains("line 1"),
        "{err}"
    );
    // Each query of the editor is read on its own.
    assert_eq!(
        first_problem("db.a.find({ a: 1 })\n\ndb.b.find();\ndb.c.countDocuments()"),
        None
    );
    let text = "db.a.find({ a: 1 })\n\ndb.b.find({ a: })";
    let (at, why) = first_problem(text).unwrap();
    assert!(at > text.find("db.b").unwrap(), "{at} {why}");
    let text = "db.a.find()\nshow dbs";
    assert_eq!(first_problem(text).map(|p| p.0), text.find("show"));
}

#[test]
fn the_explain_command_asks_for_the_plan_only() {
    let q = parse("db.orders.find({ a: 1 }, { _id: 0 }).sort({ b: -1 }).skip(2).limit(5)").unwrap();
    let cmd = q.explain_command();
    assert_eq!(cmd.get_str("verbosity").ok(), Some("queryPlanner"));
    let inner = cmd.get_document("explain").unwrap();
    assert_eq!(inner.get_str("find").ok(), Some("orders"));
    assert_eq!(inner.get_i64("limit").ok(), Some(5));
    assert_eq!(inner.get_i64("skip").ok(), Some(2));
    let agg = parse("db.orders.aggregate([{ $count: \"n\" }])").unwrap();
    let inner = agg.explain_command();
    assert!(
        inner
            .get_document("explain")
            .unwrap()
            .contains_key("cursor")
    );
}
