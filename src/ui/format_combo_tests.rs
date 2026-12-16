use super::*;
use crate::formats::FormatRegistry;

#[test]
fn empty_value_shows_the_first_entry() {
    let choices = FormatRegistry::new().save_choices();
    let first = Some(("Same", "same hint"));
    assert_eq!(shown_label("", &choices, first), "Same");
    assert_eq!(hover_text("", &choices, first, None), "same hint");
}

#[test]
fn a_known_ending_shows_its_choice() {
    let choices = FormatRegistry::new().save_choices();
    let csv = choices.iter().find(|c| c.ext() == "csv").unwrap();
    let first = Some(("Same", "same hint"));
    assert_eq!(shown_label("csv", &choices, first), csv.label());
    assert_eq!(hover_text("csv", &choices, first, None), csv.hint());
    let both = hover_text("csv", &choices, first, Some("field"));
    assert_eq!(both, format!("field\n\n{}", csv.hint()));
}

#[test]
fn an_unknown_value_without_first_shows_itself() {
    let choices = FormatRegistry::new().save_choices();
    assert_eq!(shown_label("zzz", &choices, None), "zzz");
    assert_eq!(hover_text("zzz", &choices, None, Some("field")), "field");
}
