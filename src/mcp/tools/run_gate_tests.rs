use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;

fn gate(book: &RunBook, cancel: &Arc<AtomicBool>) -> RunGate {
    RunGate::new(book.clone(), cancel.clone(), Arc::new(|| {}))
}

/// Answer the question the gate posts, from "the window's" thread.
fn answer_when_asked(book: RunBook, start: bool) -> std::thread::JoinHandle<Vec<String>> {
    std::thread::spawn(move || {
        for _ in 0..400 {
            if let Some(q) = book.pending() {
                book.answer(start);
                return q.lines;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("no question was posted");
    })
}

#[test]
fn start_and_cancel_come_back_as_the_answer() {
    let book = RunBook::default();
    let cancel = Arc::new(AtomicBool::new(false));
    for start in [true, false] {
        let window = answer_when_asked(book.clone(), start);
        let got = gate(&book, &cancel)
            .ask(vec!["reads 3 schemas".into()])
            .unwrap();
        assert_eq!(got, start);
        assert_eq!(window.join().unwrap(), ["reads 3 schemas"]);
        assert!(book.pending().is_none(), "the question stays open");
    }
}

#[test]
fn a_stopped_turn_or_a_left_chat_refuses() {
    let book = RunBook::default();
    let cancel = Arc::new(AtomicBool::new(true));
    assert!(gate(&book, &cancel).ask(vec![]).is_err());
    assert!(book.pending().is_none());

    let cancel = Arc::new(AtomicBool::new(false));
    book.close();
    assert!(gate(&book, &cancel).ask(vec![]).is_err());

    let book = RunBook::default();
    let g = gate(&book, &cancel);
    let stopper = {
        let cancel = cancel.clone();
        let book = book.clone();
        std::thread::spawn(move || {
            while book.pending().is_none() {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            cancel.store(true, Ordering::Relaxed);
        })
    };
    assert!(
        g.ask(vec!["x".into()]).is_err(),
        "Stop while waiting refuses"
    );
    stopper.join().unwrap();
    assert!(book.pending().is_none());
}
