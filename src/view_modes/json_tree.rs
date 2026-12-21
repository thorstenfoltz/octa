use crate::app::state::{NavDir, TabState};
use crate::ui;
use octa::data::json_util;
use octa::data::search::RowMatcher;

use eframe::egui;
use egui::{Color32, RichText};
use ui::theme::ThemeMode;

/// Which TabState field the tree view is bound to, plus how to serialize
/// edits back into `raw_content`. Lets `render_json_tree_view`,
/// `render_yaml_tree_view` and the graph share one implementation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TreeKind {
    Json,
    Yaml,
}

impl TreeKind {
    pub(super) fn value(self, tab: &TabState) -> Option<&serde_json::Value> {
        match self {
            TreeKind::Json => tab.json_value.as_ref(),
            TreeKind::Yaml => tab.yaml_value.as_ref(),
        }
    }
    fn value_mut(self, tab: &mut TabState) -> Option<&mut serde_json::Value> {
        match self {
            TreeKind::Json => tab.json_value.as_mut(),
            TreeKind::Yaml => tab.yaml_value.as_mut(),
        }
    }
    /// `before` is the text the document was read from and `renamed` the
    /// (old, new) path of a key the edit renamed: YAML keeps each text quoted
    /// or bare as `before` had it.
    fn serialize_pretty(
        self,
        value: &serde_json::Value,
        before: &str,
        renamed: Option<(&str, &str)>,
    ) -> Option<String> {
        match self {
            // Long numbers were kept as marked strings; written back bare.
            TreeKind::Json => serde_json::to_string_pretty(value)
                .ok()
                .map(|t| octa::formats::json_reader::restore_long_numbers(&t)),
            TreeKind::Yaml => octa::formats::yaml_reader::tree_to_yaml(value, before, renamed).ok(),
        }
    }
    fn copy_label(self) -> String {
        octa::i18n::t(match self {
            TreeKind::Json => "views.copy_json",
            TreeKind::Yaml => "views.copy_yaml",
        })
    }
    pub(super) fn show_unavailable(self, ui: &mut egui::Ui) {
        let label = octa::i18n::t(match self {
            TreeKind::Json => "views.json_unavailable",
            TreeKind::Yaml => "views.yaml_unavailable",
        });
        ui.centered_and_justified(|ui| {
            let weak = ui.visuals().weak_text_color();
            ui.label(RichText::new(label).size(16.0).color(weak));
        });
    }

    /// Change the document and write the new text. Nothing is written when
    /// `change` says it did not work. `renamed`: see [`Self::serialize_pretty`].
    fn edit(
        self,
        tab: &mut TabState,
        renamed: Option<(&str, &str)>,
        change: impl FnOnce(&mut serde_json::Value) -> bool,
    ) {
        if self.value_mut(tab).is_some_and(change)
            && let Some(text) = self.value(tab).and_then(|v| {
                self.serialize_pretty(v, tab.raw_content.as_deref().unwrap_or(""), renamed)
            })
        {
            tab.raw_content = Some(text);
            tab.raw_content_modified = true;
        }
    }

    /// Enter in the field of a value: the document takes what was typed.
    pub(super) fn commit_value(self, tab: &mut TabState) {
        if let Some(path) = tab.json_edit_path.clone() {
            // The unfolded document was the *old* value's. Fold rather than
            // re-parse: the new text may not be JSON any more.
            tab.json_nested_docs.remove(&path);
            let typed = std::mem::take(&mut tab.json_edit_buffer);
            self.edit(tab, None, |root| {
                json_util::navigate_mut(root, &path).is_ok_and(|value| {
                    // Nothing typed, nothing written.
                    let changed = leaf_edit_text(value) != typed;
                    if changed {
                        *value = json_util::edited_leaf(value, &typed);
                    }
                    changed
                })
            });
        }
        close_value_field(tab);
    }

    /// Enter in the field of a key: the key takes the typed name.
    pub(super) fn commit_key(self, tab: &mut TabState) {
        if let Some(path) = tab.tree_key_edit_path.clone()
            && let Some((parent, old_key)) = json_util::parent_and_key(&path)
        {
            let new_key = tab.tree_key_edit_buffer.trim().to_string();
            let new_path = json_util::child_path(&parent, &new_key);
            let mut renamed = false;
            self.edit(tab, Some((&path, &new_path)), |root| {
                renamed = new_key != old_key
                    && json_util::rename_object_key_at_path(root, &parent, &old_key, &new_key)
                        .is_ok();
                renamed
            });
            if renamed {
                move_open_paths(tab, &path, &new_path);
            }
        }
        close_key_field(tab);
    }

    /// The whole document as text, for the clipboard.
    fn text(self, tab: &TabState) -> String {
        tab.raw_content.clone().unwrap_or_else(|| {
            self.value(tab)
                .and_then(|v| self.serialize_pretty(v, "", None))
                .unwrap_or_default()
        })
    }

    /// Right-click copy on `response`, and Ctrl+C while no field is open and
    /// no text is marked.
    pub(super) fn offer_copy(self, ui: &egui::Ui, response: &egui::Response, tab: &TabState) {
        response.context_menu(|ui| self.copy_entry(ui, tab));
        self.copy_on_ctrl_c(ui, tab);
    }

    /// The menu entry that copies the whole document.
    pub(super) fn copy_entry(self, ui: &mut egui::Ui, tab: &TabState) {
        if ui.button(self.copy_label()).clicked() {
            ui.ctx().copy_text(self.text(tab));
            ui.close();
        }
    }

    pub(super) fn copy_on_ctrl_c(self, ui: &egui::Ui, tab: &TabState) {
        if tab.json_edit_path.is_none() && octa::ui::text_selection::copy_pressed(ui.ctx()) {
            ui.ctx().copy_text(self.text(tab));
        }
    }
}

pub(super) fn close_value_field(tab: &mut TabState) {
    tab.json_edit_path = None;
    tab.json_edit_buffer.clear();
    tab.json_edit_width = None;
}

pub(super) fn close_key_field(tab: &mut TabState) {
    tab.tree_key_edit_path = None;
    tab.tree_key_edit_buffer.clear();
}

/// A renamed key keeps what was open under it open: its paths follow it.
fn move_open_paths(tab: &mut TabState, old: &str, new: &str) {
    let below = |path: &str| {
        path.strip_prefix(old)
            .filter(|rest| rest.is_empty() || rest.starts_with(['.', '[', NESTED_MARK]))
            .map(|rest| format!("{new}{rest}"))
    };
    tab.json_tree_expanded = std::mem::take(&mut tab.json_tree_expanded)
        .into_iter()
        .map(|p| below(&p).unwrap_or(p))
        .collect();
    tab.json_nested_docs = std::mem::take(&mut tab.json_nested_docs)
        .into_iter()
        .map(|(p, doc)| (below(&p).unwrap_or(p), doc))
        .collect();
}

/// Fixed height of one tree row, in sync with `ScrollArea::show_rows`
/// virtualization. Each row is rendered via `allocate_ui_with_layout` at
/// exactly this height (vertically centred, zero inter-row spacing), so the
/// jump-to-match scroll offset (`8.0 + target * JSON_ROW_HEIGHT`) always
/// lands the target row in the same place `show_rows` painted it.
const JSON_ROW_HEIGHT: f32 = 20.0;

/// The tree's rows as last flattened, kept on the tab between frames.
///
/// `flatten` walks every open node and allocates a path per row, so doing it
/// each frame cost a frame's time on a big open tree (100,000 MongoDB
/// documents) although only a screenful is drawn. The rows are rebuilt only
/// when what they show changes: every place that changes the tree's value,
/// its open nodes or its unfolded strings drops them (`TabState::
/// json_tree_rows = None`).
pub(crate) struct TreeRows {
    kind: TreeKind,
    rows: Vec<JsonRow>,
}

/// One renderable row in the flattened JSON tree.
struct JsonRow {
    path: String,
    depth: usize,
    key: Option<String>,
    is_index: bool,
    is_last: bool,
    kind: JsonRowKind,
}

enum JsonRowKind {
    /// Opening line of an object/array (with arrow).
    Open {
        is_object: bool,
        count: usize,
        is_expanded: bool,
    },
    /// Closing brace/bracket of an object/array.
    Close { is_object: bool },
    /// Leaf value (string/number/bool/null), a copy so the rows can be kept
    /// between frames.
    Leaf { value: serde_json::Value },
}

/// Cheap shape test for "this string might be a JSON document". Runs per
/// frame for every visible leaf, so it must not parse: the real parse happens
/// once, when the user actually unfolds the value.
fn looks_like_nested_json(s: &str) -> bool {
    let t = s.trim();
    t.len() > 2
        && ((t.starts_with('{') && t.ends_with('}')) || (t.starts_with('[') && t.ends_with(']')))
}

/// Separates a leaf's own path from a path *inside* the JSON document that
/// leaf's string holds. Paths are otherwise built from keys and indices
/// (`orders[0].id`), so a path carrying this control character is one the
/// file does not have: display-only, never edited or written back.
const NESTED_MARK: char = '\u{1}';

/// Is this row part of an unfolded nested document rather than the file?
fn is_nested_path(path: &str) -> bool {
    path.contains(NESTED_MARK)
}

/// Parse a string that holds a JSON document. A value that only looked like
/// JSON comes back as the parse error, shown as a single leaf, rather than
/// unfolding to nothing.
fn parse_nested_json(s: &str) -> serde_json::Value {
    serde_json::from_str(s).unwrap_or_else(|e| {
        serde_json::Value::String(format!("{} ({e})", octa::i18n::t("view.jt_nested_invalid")))
    })
}

/// How deep a chain of JSON-inside-JSON one click follows, and how many
/// documents it may parse on the way.
///
/// A file that encodes JSON as a string usually does it more than once: the
/// blob holds records, and a field of each record is another blob. Unfolding
/// one level left the rest as a single endless line, which is the whole
/// complaint the unfold exists to answer.
///
/// ponytail: a flat budget rather than a size-aware one. Both limits are
/// generous for hand-inspected files; make them settings if someone opens a
/// blob that needs more.
const NESTED_MAX_DEPTH: usize = 8;
const NESTED_MAX_DOCS: usize = 4000;

/// String leaves inside `value` that are themselves JSON, as
/// `(path, contents)`. Paths are built exactly as [`flatten`] builds them, or
/// the cache lookup would miss.
fn nested_json_strings(value: &serde_json::Value, path: &str, out: &mut Vec<(String, String)>) {
    match value {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                nested_json_strings(v, &json_util::child_path(path, k), out);
            }
        }
        serde_json::Value::Array(arr) => {
            for (i, v) in arr.iter().enumerate() {
                nested_json_strings(v, &json_util::index_path(path, i), out);
            }
        }
        serde_json::Value::String(s) if looks_like_nested_json(s) => {
            out.push((path.to_string(), s.clone()));
        }
        _ => {}
    }
}

/// Unfold the JSON document held in `raw` under `path`, then keep going into
/// every string leaf of it that is itself JSON. Fills `docs` with one parsed
/// document per unfolded leaf and `expanded` with every path to open, so one
/// click opens the whole chain instead of its first link.
fn unfold_nested_json(
    raw: &str,
    path: &str,
    docs: &mut std::collections::HashMap<String, serde_json::Value>,
    expanded: &mut std::collections::HashSet<String>,
    depth: usize,
) {
    if docs.len() >= NESTED_MAX_DOCS {
        return;
    }
    let doc = parse_nested_json(raw);
    let prefix = format!("{path}{NESTED_MARK}");
    expanded.extend(json_util::collect_json_paths_under(&doc, &prefix));
    if depth < NESTED_MAX_DEPTH {
        let mut inner = Vec::new();
        nested_json_strings(&doc, &prefix, &mut inner);
        for (inner_path, contents) in inner {
            unfold_nested_json(&contents, &inner_path, docs, expanded, depth + 1);
        }
    }
    docs.insert(path.to_string(), doc);
}

/// Render the interactive JSON tree view (Firefox-style collapsible tree).
pub fn render_json_tree_view(
    ui: &mut egui::Ui,
    tab: &mut TabState,
    theme_mode: ThemeMode,
    readonly: bool,
) {
    render_value_tree(ui, tab, theme_mode, TreeKind::Json, readonly);
}

/// Render the interactive YAML tree view. Shares the JSON tree's renderer -
/// YAML is parsed once at load time, converted to a `serde_json::Value`, and
/// stored on `TabState.yaml_value`. Edits are serialized back as YAML when
/// the user commits a leaf change.
pub fn render_yaml_tree_view(
    ui: &mut egui::Ui,
    tab: &mut TabState,
    theme_mode: ThemeMode,
    readonly: bool,
) {
    render_value_tree(ui, tab, theme_mode, TreeKind::Yaml, readonly);
}

fn render_value_tree(
    ui: &mut egui::Ui,
    tab: &mut TabState,
    theme_mode: ThemeMode,
    kind: TreeKind,
    readonly: bool,
) {
    // A field left open when read-only mode came on would still write on Enter.
    if readonly {
        tab.json_edit_path = None;
        tab.tree_key_edit_path = None;
        tab.tree_add_key_path = None;
    }
    if kind.value(tab).is_none() {
        kind.show_unavailable(ui);
        return;
    }

    // Overriding the local selection background prevents the
    // accent-on-accent collapse the user reported: drag-selected text in
    // tree labels was nearly invisible because keys are rendered in
    // `colors.accent` and the theme's `selection.bg_fill` is the same
    // accent at low opacity.
    let select_bg = if theme_mode.is_dark() {
        Color32::from_rgba_unmultiplied(80, 80, 80, 200)
    } else {
        Color32::from_rgba_unmultiplied(40, 40, 40, 80)
    };
    ui.style_mut().visuals.selection.bg_fill = select_bg;

    let colors = ui::theme::ThemeColors::for_mode(theme_mode);
    let file_max_depth = tab.json_file_max_depth;

    if tab.json_expand_depth > file_max_depth {
        tab.json_expand_depth = file_max_depth;
        tab.json_expand_depth_str = tab.json_expand_depth.to_string();
    }

    let mut apply_depth: Option<usize> = None;
    let mut expand_all = false;
    let mut collapse_all = false;

    octa::ui::control_row::control_line(ui, |ui| {
        if ui.button(octa::i18n::t("view.jt_expand")).clicked() {
            expand_all = true;
        }
        if ui.button(octa::i18n::t("view.jt_collapse")).clicked() {
            collapse_all = true;
        }
        ui.separator();
        ui.label(octa::i18n::t("view.jt_depth"));
        let response = ui.add(
            egui::TextEdit::singleline(&mut tab.json_expand_depth_str)
                .desired_width(30.0)
                .horizontal_align(egui::Align::Center),
        );
        if response.changed()
            && let Ok(n) = tab.json_expand_depth_str.parse::<usize>()
        {
            tab.json_expand_depth = n.min(file_max_depth);
        }
        if response.lost_focus() {
            tab.json_expand_depth = tab.json_expand_depth.min(file_max_depth);
            tab.json_expand_depth_str = tab.json_expand_depth.to_string();
        }
        ui.label(format!("/ {file_max_depth}"));
        let enter_pressed = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.button(octa::i18n::t("common.apply")).clicked() || enter_pressed {
            apply_depth = Some(tab.json_expand_depth);
        }
    });
    ui.add_space(4.0);

    if expand_all || collapse_all || apply_depth.is_some() {
        tab.json_tree_rows = None;
    }
    if expand_all {
        if let Some(v) = kind.value(tab) {
            tab.json_tree_expanded = json_util::collect_json_paths(v, None);
        }
    } else if collapse_all {
        tab.json_tree_expanded.clear();
        tab.json_nested_docs.clear();
    } else if let Some(d) = apply_depth
        && let Some(v) = kind.value(tab)
    {
        tab.json_tree_expanded = json_util::collect_json_paths(v, Some(d));
    }

    let remaining_rect = ui.available_rect_before_wrap();
    let bg_response = ui.interact(
        remaining_rect,
        ui.id().with("json_tree_ctx"),
        egui::Sense::click(),
    );

    // The rows of the last frame unless something they show changed (see
    // `TreeRows`). Taken out of the tab while drawing, so the closure below
    // can still borrow the tab's edit fields, and put back at the end.
    let cached = tab.json_tree_rows.take().filter(|c| c.kind == kind);
    let cache = cached.unwrap_or_else(|| {
        let value_ref: &serde_json::Value = match kind {
            TreeKind::Json => tab.json_value.as_ref().expect("checked above"),
            TreeKind::Yaml => tab.yaml_value.as_ref().expect("checked above"),
        };
        let mut rows: Vec<JsonRow> = Vec::new();
        flatten(
            value_ref,
            "",
            NodePos {
                key: None,
                is_index: false,
                depth: 0,
                is_last: true,
            },
            &tab.json_tree_expanded,
            &tab.json_nested_docs,
            &mut rows,
        );
        TreeRows { kind, rows }
    });
    let rows = &cache.rows;

    // Highlight search (always on for tree views): find the rows whose key or
    // leaf value matches, drive the toolbar count, and let the user step
    // through them. Rows are flattened in full above even though the ScrollArea
    // virtualizes painting, so the match set covers the whole tree.
    let matcher = tab.highlight_matcher();
    let (hl_normal, hl_active) = ui::search_highlight::highlight_colors(&colors);
    let match_indices: Vec<usize> = match matcher.as_ref() {
        Some(m) => rows
            .iter()
            .enumerate()
            .filter(|(_, r)| json_row_matches(r, m))
            .map(|(i, _)| i)
            .collect(),
        None => Vec::new(),
    };
    tab.search_nav.match_count = match_indices.len();
    if tab.search_nav.current >= tab.search_nav.match_count {
        tab.search_nav.current = 0;
    }
    let mut scroll_to_offset: Option<f32> = None;
    if let Some(dir) = tab.search_nav.pending_jump.take()
        && !match_indices.is_empty()
    {
        let n = match_indices.len();
        tab.search_nav.current = match dir {
            NavDir::Next => (tab.search_nav.current + 1) % n,
            NavDir::Prev => (tab.search_nav.current + n - 1) % n,
        };
        let target = match_indices[tab.search_nav.current];
        scroll_to_offset = Some(8.0 + target as f32 * JSON_ROW_HEIGHT);
    }
    let current_target: Option<usize> = match_indices.get(tab.search_nav.current).copied();
    let match_set: std::collections::HashSet<usize> = match_indices.into_iter().collect();

    let mut toggle_path: Option<String> = None;
    let mut nested_toggle: Option<(String, String)> = None;
    let mut edit_request: Option<(String, String)> = None;
    let mut key_edit_request: Option<(String, String)> = None;
    let mut add_key_request: Option<String> = None;
    let mut edit_commit = false;
    let mut edit_cancel = false;
    let mut key_edit_commit = false;
    let mut key_edit_cancel = false;
    let mut add_key_commit = false;
    let mut add_key_cancel = false;

    let mut scroll_area = egui::ScrollArea::both().auto_shrink([false, false]);
    if let Some(off) = scroll_to_offset {
        scroll_area = scroll_area.vertical_scroll_offset(off);
    }
    // `show_rows` computes its virtual row stride (JSON_ROW_HEIGHT +
    // item_spacing.y) from THIS outer `ui` before the closure below ever runs,
    // so the spacing must be zeroed here - zeroing it inside the closure is too
    // late to change the stride already baked into `show_rows`, and would leave
    // it wider than the rows actually render at, drifting the jump-to-match
    // scroll offset for deep matches.
    ui.spacing_mut().item_spacing.y = 0.0;
    scroll_area.show_rows(ui, JSON_ROW_HEIGHT, rows.len(), |ui, range| {
        ui.add_space(8.0);
        for i in range {
            let row = &rows[i];
            // Rows unfolded out of a string's own JSON document: shown, never
            // edited. They are not in the file, so a rename, a new key or a
            // changed value would have nowhere to go.
            let nested = is_nested_path(&row.path);
            let read_only = readonly || nested;
            let comma = if row.is_last { "" } else { "," };
            // Highlight background for this node when its key/value matches.
            // Painted as a zero-margin Frame fill so it sits behind the row
            // text without touching the per-label render helpers.
            let row_hl: Color32 = if match_set.contains(&i) {
                if current_target == Some(i) {
                    hl_active
                } else {
                    hl_normal
                }
            } else {
                Color32::TRANSPARENT
            };
            egui::Frame::NONE.fill(row_hl).show(ui, |ui| {
                let width = ui.available_width();
                ui.allocate_ui_with_layout(
                    egui::vec2(width, JSON_ROW_HEIGHT),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.add_space(16.0 + row.depth as f32 * 20.0);
                        match &row.kind {
                            JsonRowKind::Open {
                                is_object,
                                count,
                                is_expanded,
                            } => {
                                let arrow = if *is_expanded { "\u{25BC}" } else { "\u{25B6}" };
                                if ui
                                    .add(
                                        egui::Label::new(
                                            RichText::new(arrow)
                                                .font(mono())
                                                .color(colors.text_muted),
                                        )
                                        .selectable(false)
                                        .sense(egui::Sense::click()),
                                    )
                                    .clicked()
                                {
                                    toggle_path = Some(row.path.clone());
                                }
                                if let Some(req) = render_key_or_edit(
                                    ui,
                                    row.key.as_deref(),
                                    row.is_index,
                                    &row.path,
                                    tab.tree_key_edit_path.as_deref(),
                                    &mut tab.tree_key_edit_buffer,
                                    &colors,
                                ) && !read_only
                                {
                                    key_edit_request = Some(req);
                                }
                                if *is_expanded {
                                    let opener = if *is_object { "{" } else { "[" };
                                    ui.label(
                                        RichText::new(opener)
                                            .font(mono())
                                            .color(colors.text_primary),
                                    );
                                    if *is_object && !nested {
                                        let hint = octa::i18n::t("view.jt_add_key");
                                        let add = ui
                                            .add_enabled(!readonly, egui::Button::new("+").small());
                                        if add.clicked() {
                                            add_key_request = Some(row.path.clone());
                                        }
                                        add.on_hover_text(&hint).on_disabled_hover_text(
                                            ui::menu_entry::disabled_tip(
                                                &hint,
                                                &octa::i18n::t("context_menu.header_row_readonly"),
                                            ),
                                        );
                                    }
                                } else {
                                    let summary = if *is_object {
                                        format!(
                                            "{{...}} {}{comma}",
                                            octa::i18n::t("views.tree_keys")
                                                .replace("{n}", &count.to_string())
                                        )
                                    } else {
                                        format!(
                                            "[...] {}{comma}",
                                            octa::i18n::t("views.tree_items")
                                                .replace("{n}", &count.to_string())
                                        )
                                    };
                                    ui.label(
                                        RichText::new(summary)
                                            .font(mono())
                                            .color(colors.text_muted),
                                    );
                                }
                                // Inline new-key prompt rendered immediately
                                // beneath the open object's "{". Lets the user
                                // type the new key name; Enter commits, Esc cancels.
                                if *is_expanded
                                    && *is_object
                                    && tab.tree_add_key_path.as_deref() == Some(&row.path)
                                {
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new(octa::i18n::t("view.jt_new_key"))
                                            .font(mono())
                                            .color(colors.text_muted),
                                    );
                                    let resp = ui.add(
                                        egui::TextEdit::singleline(&mut tab.tree_add_key_buffer)
                                            .font(mono())
                                            .desired_width(140.0),
                                    );
                                    if !resp.has_focus() && !resp.gained_focus() {
                                        resp.request_focus();
                                    }
                                }
                            }
                            JsonRowKind::Close { is_object } => {
                                let closer = if *is_object { "}" } else { "]" };
                                ui.label(
                                    RichText::new(format!("{closer}{comma}"))
                                        .font(mono())
                                        .color(colors.text_primary),
                                );
                            }
                            JsonRowKind::Leaf { value } => {
                                ui.add_space(18.0);
                                if let Some(req) = render_key_or_edit(
                                    ui,
                                    row.key.as_deref(),
                                    row.is_index,
                                    &row.path,
                                    tab.tree_key_edit_path.as_deref(),
                                    &mut tab.tree_key_edit_buffer,
                                    &colors,
                                ) && !read_only
                                {
                                    key_edit_request = Some(req);
                                }
                                let is_editing = tab.json_edit_path.as_deref() == Some(&row.path);
                                if is_editing {
                                    if tab.json_edit_width.is_none() {
                                        let display =
                                            format!("{}{comma}", json_util::leaf_text(value));
                                        let measured = ui.fonts_mut(|f| {
                                            f.layout_no_wrap(display, mono(), colors.text_primary)
                                                .size()
                                                .x
                                        });
                                        tab.json_edit_width = Some(measured.max(200.0) + 16.0);
                                    }
                                    let width = tab.json_edit_width.unwrap_or(200.0);
                                    let response = ui.add(
                                        egui::TextEdit::singleline(&mut tab.json_edit_buffer)
                                            .font(mono())
                                            .desired_width(width)
                                            .min_size(egui::vec2(width, 0.0)),
                                    );
                                    if !response.has_focus() && !response.gained_focus() {
                                        response.request_focus();
                                    }
                                    ui.label(
                                        RichText::new(comma).font(mono()).color(colors.text_muted),
                                    );
                                } else {
                                    let display = format!("{}{comma}", json_util::leaf_text(value));
                                    let color = json_value_color(value, &colors);
                                    let response = ui.add(
                                        egui::Label::new(
                                            RichText::new(display).font(mono()).color(color),
                                        )
                                        .selectable(true)
                                        .sense(egui::Sense::click()),
                                    );
                                    if response.double_clicked() && !read_only {
                                        edit_request =
                                            Some((row.path.clone(), leaf_edit_text(value)));
                                    }
                                    // Unfold a string whose content is itself
                                    // a JSON document.
                                    if let serde_json::Value::String(sv) = value
                                        && looks_like_nested_json(sv)
                                    {
                                        let open = tab.json_nested_docs.contains_key(&row.path);
                                        let glyph = if open { "[-]" } else { "[+]" };
                                        ui.add_space(4.0);
                                        if ui
                                            .add(
                                                egui::Label::new(
                                                    RichText::new(glyph)
                                                        .font(mono())
                                                        .color(colors.text_muted),
                                                )
                                                .sense(egui::Sense::click()),
                                            )
                                            .on_hover_text(octa::i18n::t("view.jt_nested_hint"))
                                            .clicked()
                                        {
                                            nested_toggle = Some((row.path.clone(), sv.clone()));
                                        }
                                    }
                                }
                            }
                        }
                    },
                );
            });
        }
    });

    if tab.json_edit_path.is_some() {
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            edit_cancel = true;
        } else if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            edit_commit = true;
        }
    }
    if tab.tree_key_edit_path.is_some() {
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            key_edit_cancel = true;
        } else if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            key_edit_commit = true;
        }
    }
    if tab.tree_add_key_path.is_some() {
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            add_key_cancel = true;
        } else if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            add_key_commit = true;
        }
    }

    // Kept for the next frame unless this one changed what the rows show.
    if toggle_path.is_none()
        && nested_toggle.is_none()
        && !edit_commit
        && !key_edit_commit
        && !add_key_commit
    {
        tab.json_tree_rows = Some(cache);
    }

    if let Some(p) = toggle_path
        && !tab.json_tree_expanded.remove(&p)
    {
        tab.json_tree_expanded.insert(p);
    }
    // Parse once, here: `flatten` then reads the cached documents every frame.
    if let Some((path, raw)) = nested_toggle {
        let prefix = format!("{path}{NESTED_MARK}");
        if tab.json_nested_docs.remove(&path).is_some() {
            // Folding drops the whole chain this leaf opened, not just its
            // first link.
            tab.json_nested_docs.retain(|p, _| !p.starts_with(&prefix));
            tab.json_tree_expanded.retain(|p| !p.starts_with(&prefix));
        } else {
            unfold_nested_json(
                &raw,
                &path,
                &mut tab.json_nested_docs,
                &mut tab.json_tree_expanded,
                0,
            );
        }
    }
    if let Some((path, buf)) = edit_request {
        tab.json_edit_path = Some(path);
        tab.json_edit_buffer = buf;
        tab.json_edit_width = None;
    }
    if let Some((path, buf)) = key_edit_request {
        tab.tree_key_edit_path = Some(path);
        tab.tree_key_edit_buffer = buf;
    }
    if let Some(parent_path) = add_key_request {
        tab.tree_add_key_path = Some(parent_path);
        tab.tree_add_key_buffer.clear();
    }
    if edit_commit {
        kind.commit_value(tab);
    } else if edit_cancel {
        close_value_field(tab);
    }

    if key_edit_commit {
        kind.commit_key(tab);
    } else if key_edit_cancel {
        close_key_field(tab);
    }

    if add_key_commit {
        if let Some(parent_path) = tab.tree_add_key_path.clone() {
            let new_key = tab.tree_add_key_buffer.trim().to_string();
            if !new_key.is_empty() {
                kind.edit(tab, None, |root| {
                    json_util::add_object_key_at_path(
                        root,
                        &parent_path,
                        &new_key,
                        serde_json::Value::String(String::new()),
                    )
                    .is_ok()
                });
            }
        }
        tab.tree_add_key_path = None;
        tab.tree_add_key_buffer.clear();
    } else if add_key_cancel {
        tab.tree_add_key_path = None;
        tab.tree_add_key_buffer.clear();
    }

    kind.offer_copy(ui, &bg_response, tab);
}

fn mono() -> egui::FontId {
    egui::FontId::new(13.0, egui::FontFamily::Monospace)
}

/// Render a row's key. Returns `Some((row_path, initial_buffer))` when the
/// user double-clicked an editable (non-index) key, signalling the caller to
/// enter rename mode. Array indices are non-editable - JSON/YAML arrays
/// don't have user-facing labels so `[0]` etc. are display-only.
fn render_key_or_edit(
    ui: &mut egui::Ui,
    key: Option<&str>,
    is_index: bool,
    row_path: &str,
    edit_path: Option<&str>,
    edit_buffer: &mut String,
    colors: &ui::theme::ThemeColors,
) -> Option<(String, String)> {
    let k = key?;

    let editing = !is_index && edit_path == Some(row_path);
    if editing {
        // Inline TextEdit for the renamed key. Width tracks the buffer so
        // typing a longer name doesn't get visually clipped.
        let measured = ui
            .fonts_mut(|f| {
                f.layout_no_wrap(edit_buffer.clone(), mono(), colors.text_primary)
                    .size()
                    .x
            })
            .max(60.0)
            + 16.0;
        let response = ui.add(
            egui::TextEdit::singleline(edit_buffer)
                .font(mono())
                .desired_width(measured),
        );
        if !response.has_focus() && !response.gained_focus() {
            response.request_focus();
        }
        ui.label(RichText::new(":").font(mono()).color(colors.accent));
        ui.add_space(4.0);
        return None;
    }

    let label = if is_index {
        format!("{k}:")
    } else {
        format!("\"{k}\":")
    };
    let key_color = if is_index {
        colors.text_muted
    } else {
        colors.accent
    };
    let resp = ui.add(
        egui::Label::new(RichText::new(label).font(mono()).color(key_color))
            .selectable(true)
            .sense(egui::Sense::click()),
    );
    let mut request = None;
    if resp.double_clicked() && !is_index {
        request = Some((row_path.to_string(), k.to_string()));
    }
    ui.add_space(4.0);
    request
}

/// Whether a flattened tree row matches the search query (key text or, for a
/// leaf, its unquoted value). Drives the always-on highlight in tree views.
fn json_row_matches(row: &JsonRow, m: &RowMatcher) -> bool {
    if let Some(k) = &row.key
        && m.matches(k)
    {
        return true;
    }
    match &row.kind {
        JsonRowKind::Leaf { value } => m.matches(&leaf_edit_text(value)),
        _ => false,
    }
}

pub(super) fn leaf_edit_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(s) => octa::formats::json_reader::long_number(s)
            .unwrap_or(s)
            .to_string(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Null => "null".to_string(),
        _ => String::new(),
    }
}

pub(super) fn json_value_color(
    value: &serde_json::Value,
    colors: &ui::theme::ThemeColors,
) -> Color32 {
    match value {
        serde_json::Value::String(s) if octa::formats::json_reader::long_number(s).is_some() => {
            Color32::from_rgb(30, 100, 200)
        }
        serde_json::Value::String(_) => Color32::from_rgb(10, 140, 70),
        serde_json::Value::Number(_) => Color32::from_rgb(30, 100, 200),
        serde_json::Value::Bool(_) => Color32::from_rgb(180, 80, 180),
        serde_json::Value::Null => colors.text_muted,
        _ => colors.text_primary,
    }
}

/// DFS pre-order walk of the JSON value, emitting one [`JsonRow`] per visible
/// line. Honors the `expanded` set - collapsed subtrees produce a single row
/// summary and skip their descendants.
/// Where a node sits in the tree, as one named argument.
///
/// `is_index` and `is_last` used to be two bare `bool`s a couple of positions
/// apart in `flatten`'s argument list. Swapping them still compiled: array
/// indices would render as object keys and the last-child connectors would land
/// on the wrong rows, silently and with nothing failing. Naming them at the
/// call site is the whole point of this struct.
#[derive(Clone, Copy)]
struct NodePos<'a> {
    key: Option<&'a str>,
    is_index: bool,
    depth: usize,
    is_last: bool,
}

fn flatten(
    value: &serde_json::Value,
    path: &str,
    pos: NodePos<'_>,
    expanded: &std::collections::HashSet<String>,
    nested: &std::collections::HashMap<String, serde_json::Value>,
    out: &mut Vec<JsonRow>,
) {
    let NodePos {
        key,
        is_index,
        depth,
        is_last,
    } = pos;
    match value {
        serde_json::Value::Object(map) => {
            let is_expanded = expanded.contains(path);
            out.push(JsonRow {
                path: path.to_string(),
                depth,
                key: key.map(str::to_string),
                is_index,
                is_last,
                kind: JsonRowKind::Open {
                    is_object: true,
                    count: map.len(),
                    is_expanded,
                },
            });
            if is_expanded {
                let n = map.len();
                for (i, (k, v)) in map.iter().enumerate() {
                    flatten(
                        v,
                        &json_util::child_path(path, k),
                        NodePos {
                            key: Some(k),
                            is_index: false,
                            depth: depth + 1,
                            is_last: i + 1 == n,
                        },
                        expanded,
                        nested,
                        out,
                    );
                }
                out.push(JsonRow {
                    path: path.to_string(),
                    depth,
                    key: None,
                    is_index: false,
                    is_last,
                    kind: JsonRowKind::Close { is_object: true },
                });
            }
        }
        serde_json::Value::Array(arr) => {
            let is_expanded = expanded.contains(path);
            out.push(JsonRow {
                path: path.to_string(),
                depth,
                key: key.map(str::to_string),
                is_index,
                is_last,
                kind: JsonRowKind::Open {
                    is_object: false,
                    count: arr.len(),
                    is_expanded,
                },
            });
            if is_expanded {
                let n = arr.len();
                for (i, v) in arr.iter().enumerate() {
                    let key_owned = i.to_string();
                    flatten(
                        v,
                        &json_util::index_path(path, i),
                        NodePos {
                            key: Some(&key_owned),
                            is_index: true,
                            depth: depth + 1,
                            is_last: i + 1 == n,
                        },
                        expanded,
                        nested,
                        out,
                    );
                }
                out.push(JsonRow {
                    path: path.to_string(),
                    depth,
                    key: None,
                    is_index: false,
                    is_last,
                    kind: JsonRowKind::Close { is_object: false },
                });
            }
        }
        _ => {
            out.push(JsonRow {
                path: path.to_string(),
                depth,
                key: key.map(str::to_string),
                is_index,
                is_last,
                kind: JsonRowKind::Leaf {
                    value: value.clone(),
                },
            });
            // A string holding a whole JSON document. Unfolded, it becomes
            // the same rows the file's own structure gets - keys, arrays,
            // collapsible objects - under a `NESTED_MARK` path, which is what
            // makes them display-only.
            if let Some(doc) = nested.get(path) {
                flatten(
                    doc,
                    &format!("{path}{NESTED_MARK}"),
                    NodePos {
                        key: None,
                        is_index: false,
                        depth: depth + 1,
                        is_last: true,
                    },
                    expanded,
                    nested,
                    out,
                );
            }
        }
    }
}

#[cfg(test)]
#[path = "json_tree_view_tests.rs"]
mod tests;
