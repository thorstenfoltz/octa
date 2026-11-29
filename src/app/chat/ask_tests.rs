use super::*;
use crate::app::chat::types::ToolDef;

/// A provider that answers with fixed events.
struct Fixed(Vec<ChatEvent>);

impl ChatProvider for Fixed {
    fn name(&self) -> &'static str {
        "fixed"
    }
    fn stream_turn(
        &self,
        _: &ProviderConfig,
        _: &str,
        _: &[Message],
        _: &[ToolDef],
        _: &AtomicBool,
        sink: &mut dyn FnMut(ChatEvent),
    ) -> Result<(), String> {
        self.0.iter().cloned().for_each(sink);
        Ok(())
    }
}

fn send(events: Vec<ChatEvent>) -> (Result<String, String>, (u32, u32)) {
    let cfg = ProviderConfig {
        model: String::new(),
        base_url: None,
        api_key: String::new(),
        temperature: None,
        max_tokens: None,
        reasoning: None,
        verbosity: None,
        pro_mode: false,
    };
    let mut usage = (0, 0);
    let reply = Asker {
        provider: &Fixed(events),
        cfg: &cfg,
        cancel: &AtomicBool::new(false),
    }
    .send("system", &[Message::user_text("q")], &mut usage);
    (reply, usage)
}

fn text(t: &str) -> ChatEvent {
    ChatEvent::TextDelta(t.into())
}

#[test]
fn the_reply_is_put_together_and_the_tokens_counted() {
    let (reply, usage) = send(vec![
        text("SELECT "),
        text("1"),
        ChatEvent::Usage {
            input_tokens: 7,
            output_tokens: 3,
        },
        ChatEvent::Done {
            stop_reason: StopReason::EndTurn,
        },
    ]);
    assert_eq!(reply.unwrap(), "SELECT 1");
    assert_eq!(usage, (7, 3));
}

/// It used to be thrown away, and the user read "The assistant returned
/// nothing" in its place.
#[test]
fn an_error_in_the_stream_is_the_answer() {
    let (reply, _) = send(vec![ChatEvent::Error("the model is overloaded".into())]);
    assert_eq!(reply.unwrap_err(), "the model is overloaded");
}

#[test]
fn a_reply_cut_off_at_the_token_limit_is_not_taken_for_a_whole_one() {
    let (reply, usage) = send(vec![
        text("SELECT a, "),
        ChatEvent::Usage {
            input_tokens: 1,
            output_tokens: 2,
        },
        ChatEvent::Done {
            stop_reason: StopReason::MaxTokens,
        },
    ]);
    assert_eq!(reply.unwrap_err(), octa::i18n::t("errs.ask_cut_off"));
    assert_eq!(usage, (1, 2), "still paid for");
}

#[test]
fn an_empty_reply_is_an_error() {
    assert!(send(vec![text("  \n")]).0.is_err());
}

fn column(name: &str, data_type: &str) -> ColumnInfo {
    ColumnInfo {
        name: name.into(),
        data_type: data_type.into(),
    }
}

#[test]
fn without_samples_a_column_is_its_name_and_type() {
    let columns = [column("country", "Utf8"), column("amount", "Float64")];
    assert_eq!(
        column_lines(&columns, &[]),
        "- country (Utf8)\n- amount (Float64)"
    );
}

#[test]
fn samples_are_few_short_different_and_never_binary() {
    let mut rows: Vec<Vec<CellValue>> = (0..20)
        .map(|i| {
            vec![
                CellValue::String(format!("v{}", i % 7)),
                CellValue::Binary(vec![1, 2, 3]),
                CellValue::Null,
            ]
        })
        .collect();
    rows[0][0] = CellValue::String(format!("a\n\"{}", "x".repeat(100)));
    let table = DataTable {
        columns: vec![
            column("code", "Utf8"),
            column("blob", "Binary"),
            column("none", "Utf8"),
        ],
        rows,
        ..DataTable::empty()
    };
    let samples = sample_values(&table);
    assert_eq!(samples[0].len(), SAMPLE_VALUES);
    assert_eq!(samples[0][0].chars().count(), SAMPLE_CHARS);
    assert!(samples[1].is_empty() && samples[2].is_empty());
    let lines = column_lines(&table.columns, &samples);
    assert!(
        lines.starts_with("- code (Utf8), for example \"a \\\"xxx"),
        "{lines}"
    );
    assert!(lines.contains("\"v1\", \"v2\""), "{lines}");
    assert!(lines.ends_with("- blob (Binary)\n- none (Utf8)"), "{lines}");
}

/// A row past the first thousand is not read, so a huge table costs nothing.
#[test]
fn samples_come_from_the_first_rows_only() {
    let mut rows = vec![vec![CellValue::Null]; SAMPLE_ROWS];
    rows.push(vec![CellValue::Int(7)]);
    let table = DataTable {
        columns: vec![column("n", "Int64")],
        rows,
        ..DataTable::empty()
    };
    assert_eq!(sample_values(&table), vec![Vec::<String>::new()]);
}
