use super::*;

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn each_engine_offers_the_modes_it_has() {
    let all = [
        DbWriteMode::Create,
        DbWriteMode::Replace,
        DbWriteMode::Append,
        DbWriteMode::Update(Vec::new()),
    ];
    let open = |engine| all.each_ref().map(|m| mode_blocked(engine, m).is_none());
    assert_eq!(open(None), [true; 4], "nothing picked yet blocks nothing");
    assert_eq!(open(Some(DbEngine::Postgres)), [true; 4]);
    assert_eq!(open(Some(DbEngine::MongoDb)), [true; 4]);
    assert_eq!(open(Some(DbEngine::Athena)), [true; 4]);
    assert_eq!(
        open(Some(DbEngine::Cassandra)),
        [false, false, true, true],
        "Cassandra updates by its primary key"
    );
    assert_eq!(open(Some(DbEngine::ClickHouse)), [true, true, true, false]);
    let why = mode_blocked(Some(DbEngine::ClickHouse), &all[3]).unwrap();
    assert!(why.contains("ClickHouse"), "{why}");
}

#[test]
fn the_tables_key_is_ticked_only_when_all_of_it_is_there() {
    let columns = names(&["name", "ID", "day"]);
    assert_eq!(ticks_for(&names(&["id"]), &columns), [1]);
    assert_eq!(ticks_for(&names(&["day", "id"]), &columns), [2, 1]);
    assert!(ticks_for(&names(&["id", "branch"]), &columns).is_empty());
    assert!(ticks_for(&[], &columns).is_empty());
}

#[test]
fn an_update_waits_for_a_key_except_where_the_engine_has_its_own() {
    let mut pick = KeyPick::default();
    assert!(pick.blocked(Some(DbEngine::Postgres)).is_some());
    assert!(pick.blocked(Some(DbEngine::MongoDb)).is_none());
    pick.ticked = vec![0];
    assert!(pick.blocked(Some(DbEngine::Postgres)).is_none());
    assert_eq!(pick.names(&names(&["id", "name"])), ["id"]);
}

#[test]
fn what_was_done_is_told_with_its_counts() {
    let counts = |unchanged| UpsertCounts {
        updated: 3,
        inserted: 5,
        unchanged,
    };
    assert_eq!(
        done_text("shop.items", &counts(Some(1_200))),
        "shop.items is updated. Changed: 3, New: 5, Unchanged: 1,200"
    );
    assert_eq!(
        done_text("shop.items", &counts(None)),
        "shop.items is updated. Already there: 3, New: 5",
        "a store does not tell changed from unchanged"
    );
}
