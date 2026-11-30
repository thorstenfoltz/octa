use std::time::{Duration, Instant};

use super::*;
use crate::app::ask_sql_job::tests::{app, frame, give_table, program, themed};

const ANSWER: &str = r#"cat > "$0.prompt"
echo '{"predicates":[{"column":"amount","op":">","value":"2"}]}'"#;

fn ask(app: &mut OctaApp) {
    app.start_ask_filter(&eframe::egui::Context::default());
    let started = Instant::now();
    while app.ask_filter_job.is_some() {
        assert!(started.elapsed() < Duration::from_secs(20), "still asking");
        std::thread::sleep(Duration::from_millis(20));
        app.drain_ask_filter();
    }
    if app.tabs[0].filter_dirty {
        app.recompute_filter();
    }
}

/// The question used to live in the search text, so it had to be wiped once it
/// was answered, or it would have filtered the table to nothing.
#[test]
fn the_question_stays_and_does_not_filter() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(dir.path(), ANSWER));
    give_table(&mut app);
    app.tabs[0].search_ask_mode = true;
    app.tabs[0].search_ask_input = "amounts over two".into();
    ask(&mut app);
    assert_eq!(app.tabs[0].search_ask_input, "amounts over two");
    assert_eq!(app.tabs[0].search_text, "");
    assert_eq!(app.tabs[0].filtered_rows, [1], "the answer filters");
    assert_eq!(app.ask_history.filter, ["amounts over two"]);
    assert!(
        app.search_history.iter().all(|q| q != "amounts over two"),
        "a question is no search"
    );
    let note = app.tabs[0].search_ask_note.clone().unwrap();
    assert!(!note.failed, "{}", note.text);
}

#[test]
fn a_failure_says_why_and_filters_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(
        dir.path(),
        "cat >/dev/null; echo 'plan limit reached' >&2; exit 1",
    ));
    give_table(&mut app);
    app.tabs[0].filter_dirty = true;
    app.tabs[0].search_ask_mode = true;
    app.tabs[0].search_ask_input = "amounts over two".into();
    ask(&mut app);
    let note = app.tabs[0].search_ask_note.clone().unwrap();
    assert!(note.failed && note.text.contains("plan limit reached"));
    assert_eq!(app.tabs[0].filtered_rows.len(), 2);
    assert_eq!(app.tabs[0].search_ask_input, "amounts over two");

    // And it is on screen, not only in the state.
    let ctx = themed();
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = frame(&mut app, &ctx, vec![]);
    }
    assert!(
        texts.iter().any(|(t, _)| t.contains("plan limit reached")),
        "{texts:?}"
    );
}

/// A wrong column name is told back once and put right.
#[test]
fn a_reply_that_cannot_be_used_is_asked_for_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(
        dir.path(),
        r#"if grep -q revenue; then
  echo '{"predicates":[{"column":"amount","op":">","value":"2"}]}'
else
  echo '{"predicates":[{"column":"revenue","op":">","value":"2"}]}'
fi"#,
    ));
    give_table(&mut app);
    app.tabs[0].search_ask_mode = true;
    app.tabs[0].search_ask_input = "amounts over two".into();
    ask(&mut app);
    assert_eq!(app.tabs[0].filtered_rows, [1]);
}

#[test]
fn values_are_sent_only_when_the_setting_is_on() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(dir.path(), ANSWER));
    give_table(&mut app);
    app.tabs[0].search_ask_input = "amounts over two".into();
    let prompt = |dir: &std::path::Path| std::fs::read_to_string(dir.join("stand-in.prompt"));
    ask(&mut app);
    assert!(!prompt(dir.path()).unwrap().contains("\"DE\""));
    app.settings.ask_sample_values = true;
    ask(&mut app);
    assert!(prompt(dir.path()).unwrap().contains("\"DE\""));
}

/// Typing a question, Enter, the clear button: with real input in the toolbar.
#[test]
fn the_box_in_the_toolbar_asks_and_clears() {
    use eframe::egui;
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(dir.path(), ANSWER));
    give_table(&mut app);
    app.tabs[0].filter_dirty = true;
    app.tabs[0].search_ask_mode = true;
    let ctx = themed();
    let mut texts = Vec::new();
    for _ in 0..5 {
        texts = frame(&mut app, &ctx, vec![]);
    }
    let find = |texts: &[(String, egui::Rect)], label: &str| {
        texts
            .iter()
            .find(|(t, _)| t == label)
            .unwrap_or_else(|| panic!("no {label} in {texts:?}"))
            .1
            .center()
    };
    let click = |app: &mut OctaApp, at: egui::Pos2| {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(app, &ctx, vec![egui::Event::PointerMoved(at)]);
        frame(app, &ctx, vec![button(true)]);
        frame(app, &ctx, vec![button(false)]);
    };
    click(&mut app, find(&texts, &t("search.ask_placeholder")));
    frame(&mut app, &ctx, vec![egui::Event::Text("over two".into())]);
    assert_eq!(app.tabs[0].search_ask_input, "over two");
    assert_eq!(app.tabs[0].search_text, "", "typing filters nothing");
    frame(
        &mut app,
        &ctx,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(app.ask_filter_job.is_some(), "Enter asks");
    let started = Instant::now();
    while app.ask_filter_job.is_some() && started.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(20));
        frame(&mut app, &ctx, vec![]);
    }
    frame(&mut app, &ctx, vec![]);
    texts = frame(&mut app, &ctx, vec![]);
    assert_eq!(app.tabs[0].filtered_rows, [1]);
    assert!(texts.iter().any(|(t, _)| t == "over two"), "still there");

    // The "x" on the search bar's line, right of the question.
    let question = find(&texts, "over two");
    let clear = texts
        .iter()
        .filter(|(t, at)| t == "x" && (at.center().y - question.y).abs() < 4.0)
        .map(|(_, at)| at.center())
        .find(|at| at.x > question.x)
        .expect("a clear button beside the question");
    click(&mut app, clear);
    assert_eq!(app.tabs[0].search_ask_input, "");
    assert!(app.tabs[0].search_ask_note.is_none());
    assert_eq!(app.tabs[0].filtered_rows, [1], "the filters stay");
}
