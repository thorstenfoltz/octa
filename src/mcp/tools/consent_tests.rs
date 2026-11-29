use super::*;
use std::sync::atomic::AtomicBool;

fn target(id: &str) -> ConsentTarget {
    ConsentTarget {
        kind: ConsentKind::Database,
        id: id.into(),
        name: format!("Conn {id}"),
        detail: "DuckDB, shop.duckdb".into(),
    }
}

/// A gate whose questions are answered with `answer` the moment they are
/// posted (the wake call), and the questions it was asked.
fn answered_with(
    answer: ConsentAnswer,
    free: &[&str],
) -> (ConsentGate, ConsentBook, Arc<Mutex<Vec<ConsentRequest>>>) {
    let book = ConsentBook::default();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let (b, a) = (book.clone(), asked.clone());
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        if let Some(q) = b.pending() {
            a.lock().unwrap().push(q);
            b.answer(answer);
        }
    });
    let free = free.iter().map(|s| s.to_string());
    let gate = ConsentGate::new(book.clone(), free, Arc::new(AtomicBool::new(false)), wake);
    (gate, book, asked)
}

#[test]
fn allow_is_remembered_for_the_chat() {
    let (gate, book, asked) = answered_with(ConsentAnswer::Allow, &[]);
    gate.set_call("query_db", "{\"sql\": \"select 1\"}");
    gate.check(target("db-1")).unwrap();
    gate.check(target("db-1")).unwrap();
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 1, "asked twice");
    assert_eq!(asked[0].tool, "query_db");
    assert!(asked[0].arguments.contains("select 1"));
    assert!(book.is_allowed("db:db-1"));
}

#[test]
fn a_refusal_errors_and_the_next_call_asks_again() {
    let (gate, book, asked) = answered_with(ConsentAnswer::Refuse, &[]);
    let e = gate.check(target("db-1")).unwrap_err();
    assert!(format!("{e:#}").contains("did not allow"), "{e:#}");
    assert!(gate.check(target("db-1")).is_err());
    assert_eq!(asked.lock().unwrap().len(), 2);
    assert!(!book.is_allowed("db:db-1"));
}

#[test]
fn a_connection_with_the_box_off_asks_nothing() {
    let (gate, _, asked) = answered_with(ConsentAnswer::Refuse, &["db:db-1"]);
    gate.check(target("db-1")).unwrap();
    assert!(asked.lock().unwrap().is_empty());
}

#[test]
fn cancel_ends_the_wait_and_closes_the_question() {
    let book = ConsentBook::default();
    let cancel = Arc::new(AtomicBool::new(false));
    let gate = ConsentGate::new(book.clone(), [], cancel.clone(), Arc::new(|| {}));
    let worker = std::thread::spawn(move || gate.check(target("db-1")));
    while book.pending().is_none() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    cancel.store(true, Ordering::Relaxed);
    let e = worker.join().unwrap().unwrap_err();
    assert!(format!("{e:#}").contains("stopped"), "{e:#}");
    assert!(book.pending().is_none());
}

#[test]
fn two_calls_for_one_connection_raise_one_question() {
    let book = ConsentBook::default();
    let gate = ConsentGate::new(
        book.clone(),
        [],
        Arc::new(AtomicBool::new(false)),
        Arc::new(|| {}),
    );
    let (g1, g2) = (gate.clone(), gate.clone());
    let a = std::thread::spawn(move || g1.check(target("db-1")));
    let b = std::thread::spawn(move || g2.check(target("db-1")));
    let mut questions = 0;
    while !(a.is_finished() && b.is_finished()) {
        if book.pending().is_some() {
            questions += 1;
            book.answer(ConsentAnswer::Allow);
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(a.join().unwrap().is_ok() && b.join().unwrap().is_ok());
    assert_eq!(questions, 1);
}

/// Waits until a question is open; panics after 5 seconds.
fn wait_for_question(book: &ConsentBook) {
    let start = std::time::Instant::now();
    while book.pending().is_none() {
        assert!(start.elapsed().as_secs() < 5, "no question was posted");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn a_closed_book_refuses_at_once() {
    let (gate, book, asked) = answered_with(ConsentAnswer::Allow, &[]);
    book.close();
    let e = gate.check(target("db-1")).unwrap_err();
    assert!(format!("{e:#}").contains("was closed"), "{e:#}");
    assert!(book.pending().is_none());
    assert!(asked.lock().unwrap().is_empty(), "a question was posted");
}

#[test]
fn closing_ends_an_open_question() {
    let book = ConsentBook::default();
    let gate = ConsentGate::new(
        book.clone(),
        [],
        Arc::new(AtomicBool::new(false)),
        Arc::new(|| {}),
    );
    let worker = std::thread::spawn(move || gate.check(target("db-1")));
    wait_for_question(&book);
    book.close();
    let e = worker.join().unwrap().unwrap_err();
    assert!(format!("{e:#}").contains("was closed"), "{e:#}");
    assert!(book.pending().is_none());
}
