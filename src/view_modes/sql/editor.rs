//! The SQL text editor: font selection, the autocomplete popup and the
//! deferred suggestion application.
//!
//! Split out of `view_modes/sql.rs` (1,555 lines). Code moved unchanged.

use super::*;

/// Render the editor body: a vertical ScrollArea containing a left-hand
/// line-number gutter and the `TextEdit::multiline` SQL editor. Returns the
/// TextEdit's Response so the caller can anchor the autocomplete popup.
/// `popup_open`: the suggestion list is showing, so Escape belongs to it.
pub(super) fn draw_sql_editor(
    ui: &mut egui::Ui,
    tab: &mut TabState,
    editor_id: egui::Id,
    default_row_limit: usize,
    action: &mut SqlAction,
    look: EditorLook<'_>,
    popup_open: bool,
) -> egui::Response {
    let mono = egui::FontId::new(13.0, sql_font_family(look.font, ui));
    let small_enough = tab.sql.query.len() <= look.highlight_max_bytes;
    let problems = shown_problems(ui, tab, look.finder.filter(|_| small_enough));
    let error = ui.visuals().error_fg_color;
    if let Some(first) = problems.first() {
        problem_note(ui, tab, first, problems.len());
    }
    // Server mode queries the live table, not the local `data` snapshot, so
    // the template names the tab's origin table instead. A connection this
    // tab has no table on gets no template: nothing there is known to exist.
    let hint = match (
        tab.sql_target.is_some(),
        crate::app::sql_panel::server_origin(tab),
    ) {
        (true, None) => String::new(),
        (_, Some(o)) if look.language == octa::db::QueryLanguage::MongoShell => {
            mongo_template(&o.schema, &o.table, look.target_database, default_row_limit)
        }
        (_, Some(o)) => {
            // Catalog engines (Snowflake/Databricks/BigQuery) need the full
            // three-part name; two-level engines just schema.table.
            let name = match &o.catalog {
                Some(cat) => format!("{cat}.{}.{}", o.schema, o.table),
                None => format!("{}.{}", o.schema, o.table),
            };
            format!("SELECT * FROM {name} LIMIT {default_row_limit}")
        }
        (false, None) => format!("SELECT * FROM data LIMIT {default_row_limit}"),
    };
    let weak = ui.visuals().weak_text_color();
    // The find box's matches are painted on top, found again in the text
    // being laid out (the buffer may have changed since the strip drew).
    let find_state = tab.sql.find.clone();
    // SQL is coloured like the raw view colours a `.sql` file (memoized, so
    // an unchanged buffer is not tokenised again each frame). Past the raw
    // view's size limit it is plain, with `--` comments faded so what will
    // run stands out from what will not.
    let problem_ranges: Vec<std::ops::Range<usize>> =
        problems.iter().map(|p| p.at.clone()).collect();
    // The ranges index `problems_for`; a key typed this frame changes the
    // text before it is laid out, and stale byte ranges must not cut it.
    let checked = (!problems.is_empty()).then(|| tab.sql.problems_for.clone());
    // A MongoDB query is JavaScript to the eye: coloured as a `.js` file.
    let extension = match look.language {
        octa::db::QueryLanguage::Sql => "sql",
        octa::db::QueryLanguage::MongoShell => "js",
    };
    let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap_width: f32| {
        let text = text.as_str();
        // An empty buffer stays plain: syntect gives it no section at all,
        // and the caret's height comes from the first section's font.
        let mut job = match octa::ui::syntax::syntax_for_extension(extension)
            .filter(|_| !text.is_empty() && text.len() <= look.highlight_max_bytes)
        {
            Some(syntax) => octa::ui::syntax::highlight_layout_job(
                text,
                syntax,
                octa::ui::syntax::theme_for_dark(ui.visuals().dark_mode),
                mono.clone(),
            ),
            None => plain_job(text, &mono, ui.visuals().text_color()),
        };
        job.wrap.max_width = wrap_width;
        if checked.as_deref() == Some(text) {
            mark_problems(&mut job, &problem_ranges, error);
        }
        super::find::highlight(&mut job, find_state.as_ref(), text);
        ui.fonts_mut(|f| f.layout_job(job))
    };

    egui::ScrollArea::vertical()
        .id_salt(("sql_editor_scroll", tab.sql.id))
        .auto_shrink([false; 2])
        // Shrink into the slot it is handed, all the way. egui's default
        // floor is 64px, and a slot shorter than that had the editor drawn
        // over the result pane below it.
        .min_scrolled_height(0.0)
        .show(ui, |ui| {
            let line_count = tab.sql.query.lines().count().max(1);
            let trailing = tab.sql.query.ends_with('\n');
            let effective = if trailing { line_count + 1 } else { line_count };
            let digits = format_number(effective).len().max(2);
            let desired_rows = 8.max(effective);

            let numbers: String = (1..=effective)
                .map(|n| format!("{:>width$}", format_number(n), width = digits))
                .collect::<Vec<_>>()
                .join("\n");

            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add(
                    egui::Label::new(egui::RichText::new(numbers).font(mono.clone()).color(weak))
                        .wrap_mode(egui::TextWrapMode::Extend)
                        .selectable(false),
                );
                // Tab in an empty editor takes the template as real text, caret
                // at the end, so Ctrl+Enter runs it. Consumed before the
                // TextEdit sees it, which would otherwise insert a tab.
                if !hint.is_empty()
                    && tab.sql.query.is_empty()
                    && ui.memory(|m| m.focused() == Some(editor_id))
                    && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab))
                {
                    apply_suggestion_later(tab, 0, 0, &hint, ui.ctx());
                }
                // More than one caret (Alt+click, Shift+Alt+Up/Down): the
                // keys go to every caret before the editor sees them, and
                // Escape goes back to one caret instead of leaving.
                let multi = crate::view_modes::multi_cursor::MultiCursor::before(
                    ui,
                    editor_id,
                    &mut tab.sql.query,
                    "\t",
                    true,
                );
                let filter = crate::view_modes::multi_cursor::event_filter(ui.ctx(), editor_id);
                let mut output = egui::TextEdit::multiline(&mut tab.sql.query)
                    .id(editor_id)
                    .font(mono.clone())
                    .desired_width(f32::INFINITY)
                    .desired_rows(desired_rows)
                    // Tab indents (`lock_focus`). Escape normally leaves
                    // the editor, but while the suggestion list is open it
                    // only closes the list: egui drops focus on Escape at
                    // the start of the NEXT frame unless the filter set
                    // now claims it, so consuming the key is not enough.
                    .event_filter(egui::EventFilter {
                        escape: popup_open || filter.escape,
                        ..filter
                    })
                    .layouter(&mut layouter)
                    .hint_text(hint.as_str())
                    .show(ui);
                multi.after(ui, &mut output);
                super::find::show_current(ui, tab, &mut output);
                // Hovering a marked problem names it.
                if let Some(pos) = output.response.response.hover_pos()
                    && tab.sql.problems_for == tab.sql.query
                {
                    let c = output
                        .galley
                        .cursor_from_pos(pos - output.galley_pos)
                        .index
                        .0;
                    let at =
                        crate::view_modes::text_ops::char_range_to_byte_range(&tab.sql.query, c, c)
                            .start;
                    if let Some(p) = problems.iter().find(|p| p.at.contains(&at)) {
                        output.response.response = output
                            .response
                            .response
                            .on_hover_text_at_pointer(&p.message);
                    }
                }
                let resp = output.response.response;
                if resp.changed() {
                    tab.sql.typed_at = Some(std::time::Instant::now());
                }
                // Follow a selection dragged past the edge of the editor.
                crate::view_modes::text_ops::autoscroll_while_selecting(ui, &resp);
                // Grab keyboard focus the frame after the panel opens so the
                // user can start typing immediately without clicking first.
                if tab.sql.focus_pending {
                    resp.request_focus();
                    tab.sql.focus_pending = false;
                }
                if resp.has_focus()
                    && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter))
                {
                    action.run = true;
                }
                // Suggestions belong to typing: the list opens when the text
                // changes and closes once the caret moves any other way (a
                // click, an arrow, marking text).
                let caret = egui::TextEdit::load_state(ui.ctx(), editor_id)
                    .and_then(|s| s.cursor.char_range());
                if crate::view_modes::multi_cursor::has_extras(ui.ctx(), editor_id) {
                    // Suggestions are for one word at one caret.
                    tab.sql.ac_visible = false;
                } else if resp.changed() {
                    tab.sql.ac_visible = true;
                } else if caret != tab.sql.ac_caret {
                    tab.sql.ac_visible = false;
                }
                tab.sql.ac_caret = caret;
                resp
            })
            .inner
        })
        .inner
}

pub(super) fn apply_suggestion_later(
    tab: &mut TabState,
    prefix_start: usize,
    prefix_len: usize,
    suggestion: &str,
    ctx: &egui::Context,
) {
    let end = prefix_start + prefix_len;
    if end > tab.sql.query.len() {
        return;
    }
    tab.sql.query.replace_range(prefix_start..end, suggestion);
    // The word just taken still matches itself: close the list, or it stays
    // up until Escape. The next keystroke opens it again.
    tab.sql.ac_visible = false;
    let id = editor_id(tab.sql.id);
    if let Some(mut state) = egui::TextEdit::load_state(ctx, id) {
        let new_char_idx = tab.sql.query[..prefix_start + suggestion.len()]
            .chars()
            .count();
        let ccursor = egui::text::CCursor::new(new_char_idx);
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(ccursor)));
        state.store(ctx, id);
    }
}

/// Add `text` to the editor without losing what is there: below it after a
/// blank line, marked, so Run (which runs the marked text first) runs just
/// the added query. An editor holding only whitespace simply takes `text`.
pub(crate) fn append_to_editor(tab: &mut TabState, text: &str, ctx: &egui::Context) {
    let mut query = tab.sql.query.trim_end().to_string();
    if !query.is_empty() {
        query.push_str("\n\n");
    }
    let start = query.chars().count();
    query.push_str(text);
    let end = query.chars().count();
    tab.sql.query = query;
    let id = editor_id(tab.sql.id);
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(start),
            egui::text::CCursor::new(end),
        )));
    state.store(ctx, id);
    tab.sql.focus_pending = true;
}

/// How the SQL editor draws its text: font, colours, problem marks.
#[derive(Clone, Copy)]
pub(super) struct EditorLook<'a> {
    pub font: octa::ui::settings::SqlEditorFont,
    /// What the query is written in where it runs: colours and template.
    pub language: octa::db::QueryLanguage,
    /// The Run-on connection's Database field, empty locally.
    pub target_database: &'a str,
    /// Settings > Performance > Syntax-highlight size cap: colours and
    /// problem marks stop past it, as the raw view's colours do.
    pub highlight_max_bytes: usize,
    /// Who looks for problems; `None` when Mark problems is off.
    pub finder: Option<octa::sql::problems::Finder>,
}

/// The template for a MongoDB tab's editor: its collection read the way
/// `mongosh` reads it, the database named only when the connection names
/// none (or another), and a name `db.<name>` cannot carry in quotes.
pub(super) fn mongo_template(
    database: &str,
    collection: &str,
    connection_database: &str,
    limit: usize,
) -> String {
    let coll = octa::db::mongo_shell::collection_ref(database, collection, connection_database);
    format!("{coll}.find({{}}).limit({limit})")
}

/// How long the text has to rest after a key before problems are looked for.
const PROBLEM_REST: std::time::Duration = std::time::Duration::from_millis(800);

/// The problems to show for the editor's text, looking again once the text
/// has changed and rested. Text changed by anything but typing (History,
/// Format, a file) is checked at once. Nothing while the text differs from
/// the checked one: the old ranges would point at the wrong characters.
fn shown_problems(
    ui: &egui::Ui,
    tab: &mut TabState,
    finder: Option<octa::sql::problems::Finder>,
) -> Vec<octa::sql::problems::Problem> {
    let pane = &mut tab.sql;
    let Some(finder) = finder else {
        pane.problems.clear();
        pane.problems_finder = None;
        return Vec::new();
    };
    // Switching Run on between local and a server asks the other finder.
    if pane.problems_for != pane.query || pane.problems_finder != Some(finder) {
        let waited = pane.typed_at.map_or(PROBLEM_REST, |t| t.elapsed());
        if waited < PROBLEM_REST {
            ui.ctx().request_repaint_after(PROBLEM_REST - waited);
            return Vec::new();
        }
        pane.problems = finder.find(&pane.query);
        pane.problems_for = pane.query.clone();
        pane.problems_finder = Some(finder);
    }
    pane.problems.clone()
}

/// One line under the editor naming the first problem, in the error colour,
/// on a strip of its own so the editor above shrinks rather than hides it.
fn problem_note(
    ui: &mut egui::Ui,
    tab: &TabState,
    first: &octa::sql::problems::Problem,
    count: usize,
) {
    let mut text = octa::i18n::t("sql.problem_at")
        .replace("{line}", &first.line(&tab.sql.query).to_string())
        .replace("{message}", &first.message);
    if count > 1 {
        text.push(' ');
        text.push_str(&octa::i18n::t("banner.and_more").replace("{n}", &(count - 1).to_string()));
    }
    // Cut to one line; the hover holds the whole message and what marks it.
    let hover = format!(
        "{text}\n\n{}",
        octa::i18n::t("settings_hint.sql_mark_problems")
    );
    egui::Panel::bottom(egui::Id::new(("sql_problem_note", tab.sql.id)))
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(text)
                        .small()
                        .color(ui.visuals().error_fg_color),
                )
                .truncate()
                .show_tooltip_when_elided(false),
            )
            .on_hover_text(hover);
        });
}

/// The editor's text without colours: `--` comments faded.
fn plain_job(text: &str, mono: &egui::FontId, normal: egui::Color32) -> egui::text::LayoutJob {
    let faded = normal.gamma_multiply(0.4);
    let mut job = egui::text::LayoutJob::default();
    let mut at = 0;
    for r in line_comment_ranges(text) {
        job.append(
            &text[at..r.start],
            0.0,
            egui::TextFormat::simple(mono.clone(), normal),
        );
        job.append(
            &text[r.clone()],
            0.0,
            egui::TextFormat::simple(mono.clone(), faded),
        );
        at = r.end;
    }
    job.append(
        &text[at..],
        0.0,
        egui::TextFormat::simple(mono.clone(), normal),
    );
    job
}

/// Tint and underline the problem ranges in the error colour.
fn mark_problems(
    job: &mut egui::text::LayoutJob,
    ranges: &[std::ops::Range<usize>],
    error: egui::Color32,
) {
    let tint = error.gamma_multiply(0.25);
    octa::ui::search_highlight::apply_highlight(job, ranges, None, tint, tint);
    // `apply_highlight` cut the sections at the range edges, so each one is
    // wholly inside a range or wholly outside.
    for section in &mut job.sections {
        let (a, b) = (section.byte_range.start.0, section.byte_range.end.0);
        if ranges.iter().any(|r| r.start <= a && b <= r.end) {
            section.format.underline = egui::Stroke::new(1.5, error);
        }
    }
}
