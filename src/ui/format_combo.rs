//! A ComboBox of writable formats by name, each with its one sentence on
//! hover. Batch convert and Split into files share it.

use crate::formats::SaveChoice;

/// The text the closed combo shows for `value`.
pub(crate) fn shown_label(
    value: &str,
    choices: &[SaveChoice],
    first: Option<(&str, &str)>,
) -> String {
    match choices.iter().find(|c| c.exts.iter().any(|e| e == value)) {
        Some(c) => c.label(),
        None => first
            .map(|(l, _)| l.to_string())
            .unwrap_or_else(|| value.to_string()),
    }
}

/// The hover text of the closed combo: the field's own sentence (when given)
/// above the sentence of the format shown.
pub(crate) fn hover_text(
    value: &str,
    choices: &[SaveChoice],
    first: Option<(&str, &str)>,
    field_hint: Option<&str>,
) -> String {
    let own = choices
        .iter()
        .find(|c| c.exts.iter().any(|e| e == value))
        .map(|c| c.hint())
        .or_else(|| first.map(|(_, h)| h.to_string()))
        .unwrap_or_default();
    match field_hint {
        Some(f) if own.is_empty() => f.to_string(),
        Some(f) => format!("{f}\n\n{own}"),
        None => own,
    }
}

/// Pick a format; `value` is its ending without the dot. `first` adds an
/// entry before the formats whose value is the empty string ("Same as the
/// source").
pub fn format_combo(
    ui: &mut egui::Ui,
    id: &str,
    value: &mut String,
    choices: &[SaveChoice],
    first: Option<(&str, &str)>,
) -> egui::Response {
    format_combo_hinted(ui, id, value, choices, first, None)
}

/// [`format_combo`] whose hover also explains the field itself.
pub fn format_combo_hinted(
    ui: &mut egui::Ui,
    id: &str,
    value: &mut String,
    choices: &[SaveChoice],
    first: Option<(&str, &str)>,
    field_hint: Option<&str>,
) -> egui::Response {
    let shown = shown_label(value, choices, first);
    let hint = hover_text(value, choices, first, field_hint);
    egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .show_ui(ui, |ui| {
            if let Some((label, hint)) = first {
                ui.selectable_value(value, String::new(), label)
                    .on_hover_text(hint);
            }
            for c in choices {
                ui.selectable_value(value, c.ext().to_string(), c.label())
                    .on_hover_text(c.hint());
            }
        })
        .response
        .on_hover_text(hint)
}

#[cfg(test)]
#[path = "format_combo_tests.rs"]
mod tests;
