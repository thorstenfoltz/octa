//! The Graph view: a JSON or YAML document as boxes joined by lines.
//!
//! `octa::data::json_graph` says which boxes there are and where they stand.
//! This file shows the part of that picture under the window and turns clicks
//! into the changes the tree makes: what is open is the tree's own
//! `json_tree_expanded`, and an edit goes through the tree's own commit.
//! Everything is painted into one canvas with one `ui.interact` over it, and
//! what was hit is worked out from the layout (never an `egui::Area` per box,
//! see the custom title bar note in `.claude/rules/ui.md`).

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use anyhow::Context as _;
use eframe::egui;
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};
use octa::data::chart_export;
use octa::data::json_graph::{CAPTION_H, Cell, Colours, FONT, Graph, MARK_W, PAD, ROW_H, Row};
use octa::data::json_util::{collect_json_paths, leaf_text, value_at};
use octa::i18n::t;
use octa::ui::control_row::control_row;
use octa::ui::menu_entry::menu_entry;
use octa::ui::search_highlight::highlight_colors;
use octa::ui::theme::{ThemeColors, ThemeMode};

use super::json_tree::{
    TreeKind, close_key_field, close_value_field, json_value_color, leaf_edit_text,
};
use crate::app::pushdown::{ServerTask, spawn_local_fallible};
use crate::app::state::{NavDir, OctaApp, TabState};
use crate::app::tabs::TabId;

/// How far the zoom goes in and out, against the size of the window's own
/// text. A bigger graph can go further out, as far as **Fit to window** does.
const ZOOM: std::ops::RangeInclusive<f32> = 0.1..=4.0;
/// One click on `+` or `-`.
const ZOOM_STEP: f32 = 1.25;
/// A rectangle smaller than this on a side was a slip, not an area.
const SMALLEST_AREA: f32 = 8.0;
/// Smaller text than this is not drawn: nobody reads it, and a big graph seen
/// as a whole has thousands of rows of it.
const SMALLEST_TEXT: f32 = 3.0;
/// The size a jump to a match zooms in to when the text was smaller.
const READABLE: f32 = 8.0;
/// A hover shows this much of a long value, about a screenful.
const HOVER_MAX: usize = 2_000;
/// PDF readers refuse a page longer than this on a side.
const PDF_MAX_SIDE: f32 = 14_400.0;
/// A PNG is held in memory whole, at four bytes a pixel.
const PNG_MAX_PIXELS: f32 = 64_000_000.0;

/// What the Graph view keeps on the tab, for the session.
#[derive(Default)]
pub(crate) struct GraphState {
    /// The boxes as last laid out, dropped by `TabState::tree_changed`.
    pub(crate) built: Option<Built>,
    /// How many entries a box shows whose `+N` was clicked, by its path.
    more: HashMap<String, usize>,
    /// Where the corner of the picture is, from the corner of the view.
    pan: Vec2,
    /// 1 draws the text as big as the window's own. 0 until the picture was
    /// first placed.
    zoom: f32,
    /// How big the window's own text was against the graph's, last frame: the
    /// app's zoom (status bar, Ctrl+Plus) scales the picture with it.
    base: f32,
    /// How far a box was dragged from where Octa put it, by its path. A box
    /// takes the boxes it opens along.
    moved: HashMap<String, Vec2>,
    /// Only this box and what it opens are shown: its path and caption.
    branch: Option<(String, String)>,
    /// Boxes hidden with everything they open, by path.
    hidden: HashSet<String>,
    /// What the drag going on moves.
    grab: Option<Grab>,
    /// The next drag draws the rectangle to zoom to.
    area_mode: bool,
    /// The box the context menu was opened on, by path.
    menu_box: Option<String>,
}

enum Grab {
    Picture,
    Box { path: String, alone: bool },
    Area { from: Pos2, to: Pos2 },
}

/// A context menu choice, done once the menu is drawn.
enum Pick {
    Branch(String, String),
    Hide(String),
}

pub(crate) struct Built {
    graph: Graph,
    /// What it was built for besides the document.
    limit: usize,
    language: String,
}

/// The id of the canvas of one tab: two graphs can be tiled side by side.
fn canvas_id(tab: &TabState) -> egui::Id {
    egui::Id::new(("json_graph", tab.id))
}

fn to_screen(canvas: Rect, pan: Vec2, scale: f32, (x, y): (f32, f32)) -> Pos2 {
    canvas.min + pan + egui::vec2(x, y) * scale
}

/// Zoom by `factor`, the point `at` (from the corner of the view) staying
/// where it is.
fn zoom_at(pan: &mut Vec2, zoom: &mut f32, at: Vec2, factor: f32, smallest: f32) {
    let new = (*zoom * factor).clamp(ZOOM.start().min(smallest), *ZOOM.end());
    *pan = at - (at - *pan) * (new / *zoom);
    *zoom = new;
}

/// Draw the graph of a tab. `items` is how many entries one box shows before
/// its `+N` row. Returns the export that was asked for, already running.
pub fn render_json_graph_view(
    ui: &mut egui::Ui,
    tab: &mut TabState,
    theme_mode: ThemeMode,
    readonly: bool,
    items: usize,
) -> Option<GraphExport> {
    // A field left open when read-only mode came on would still write on Enter.
    if readonly {
        close_value_field(tab);
        close_key_field(tab);
    }
    let kind = if tab.json_value.is_none() && tab.yaml_value.is_some() {
        TreeKind::Yaml
    } else {
        TreeKind::Json
    };
    // A branch that is gone (its key renamed, its value changed) gives the
    // whole document back.
    let gone = match (&tab.json_graph.branch, kind.value(tab)) {
        (Some((path, _)), Some(doc)) => !value_at(doc, path).is_some_and(opens),
        _ => false,
    };
    if gone {
        tab.json_graph.branch = None;
        tab.json_graph.built = None;
    }
    let Some(root) = kind.value(tab) else {
        kind.show_unavailable(ui);
        return None;
    };

    let state = &tab.json_graph;
    let narrowed = state.branch.is_some() || !state.hidden.is_empty();
    let (moved, mut area_mode) = (!state.moved.is_empty(), state.area_mode);
    // 0 before the picture was first placed, which places it at 100%.
    let percent = if state.zoom > 0.0 { state.zoom } else { 1.0 };
    let mut open = None;
    let (mut fit, mut show_all, mut reset) = (false, false, false);
    let mut zoom_by = None;
    let mut export_as = None;
    control_row(ui, |ui| {
        let button = |ui: &mut egui::Ui, label: &str, hint: &str| {
            ui.button(t(label)).on_hover_text(t(hint)).clicked()
        };
        // Greyed with the reason while there is nothing to undo.
        let undo = |ui: &mut egui::Ui, label: &str, hint: &str, why: Option<&str>| {
            menu_entry(ui, &t(label), &t(hint), why.map(t).as_deref())
        };
        if button(ui, "view.jt_expand", "graph.expand_hint") {
            open = Some(collect_json_paths(root, None));
        }
        if button(ui, "view.jt_collapse", "graph.collapse_hint") {
            open = Some(HashSet::from([String::new()]));
        }
        let why = (!narrowed).then_some("greyed.graph_all_shown");
        show_all = undo(ui, "graph.show_all", "graph.show_all_hint", why);
        ui.separator();
        // `-  100%  +`, as in the status bar.
        for (text, hint, factor) in [
            ("-".to_string(), "graph.zoom_out_hint", 1.0 / ZOOM_STEP),
            (
                format!("{:.0}%", percent * 100.0),
                "graph.zoom_hint",
                1.0 / percent,
            ),
            ("+".to_string(), "graph.zoom_in_hint", ZOOM_STEP),
        ] {
            if ui.button(text).on_hover_text(t(hint)).clicked() {
                zoom_by = Some(factor);
            }
        }
        fit = button(ui, "graph.fit", "graph.fit_hint");
        if ui
            .selectable_label(area_mode, t("graph.area"))
            .on_hover_text(t("graph.area_hint"))
            .clicked()
        {
            area_mode = !area_mode;
        }
        let why = (!moved).then_some("greyed.graph_not_moved");
        reset = undo(ui, "graph.reset", "graph.reset_hint", why);
        ui.separator();
        for (ext, label) in [
            ("pdf", "chart.export_pdf"),
            ("png", "chart.export_png"),
            ("svg", "chart.export_svg"),
        ] {
            if button(ui, label, "graph.export_hint") {
                export_as = Some(ext);
            }
        }
    });
    ui.add_space(4.0);
    let state = &mut tab.json_graph;
    state.area_mode = area_mode;
    if show_all {
        state.branch = None;
        state.hidden.clear();
    }
    if reset {
        state.moved.clear();
    }
    if show_all || reset {
        state.built = None;
    }
    if show_all {
        // Another picture altogether: place it anew.
        state.zoom = 0.0;
    }
    if let Some(open) = open {
        tab.json_tree_expanded = open;
        tab.json_nested_docs.clear();
        tab.tree_changed();
        tab.json_graph.zoom = 0.0;
    }

    let canvas = ui.available_rect_before_wrap();
    ui.advance_cursor_after_rect(canvas);
    let mut response = ui.interact(canvas, canvas_id(tab), Sense::click_and_drag());

    let language = octa::i18n::current_language();
    let mut graph = match tab.json_graph.built.take() {
        Some(b) if b.limit == items && b.language == language => b.graph,
        _ => build(ui, tab, kind, items),
    };
    let base = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Monospace)
        .map_or(FONT, |f| f.size)
        / FONT;
    let GraphState {
        mut pan, mut zoom, ..
    } = tab.json_graph;
    if tab.json_graph.base > 0.0 && tab.json_graph.base != base && zoom > 0.0 {
        // The app's zoom changed: the middle of the view stays in the middle.
        let middle = canvas.size() / 2.0;
        pan = middle - (middle - pan) * (base / tab.json_graph.base);
    }
    tab.json_graph.base = base;
    let size = |graph: &Graph| egui::vec2(graph.width, graph.height);
    let corner = |graph: &Graph| egui::vec2(graph.left, graph.top);
    let whole = (canvas.size() / size(&graph)).min_elem().min(base) / base;
    if fit {
        zoom = whole;
        let scale = zoom * base;
        pan = (canvas.size() - size(&graph) * scale) / 2.0 - corner(&graph) * scale;
    } else if zoom == 0.0 {
        zoom = 1.0;
        // The picture's left edge at the left, its first box's first row in
        // sight.
        let root = &graph.boxes[0];
        let top = ((canvas.height() - root.h * base) / 2.0).max(CAPTION_H * base);
        pan = egui::vec2(-graph.left, -root.y) * base + egui::vec2(0.0, top);
    }
    if let Some(factor) = zoom_by {
        zoom_at(&mut pan, &mut zoom, canvas.size() / 2.0, factor, whole);
    }
    if response.hovered() {
        // The wheel zooms at the pointer, as Ctrl+wheel and a pinch do.
        // Sideways (Shift+wheel, a touchpad) it moves the picture.
        let (wheel, pinch, pointer) = ui.input(|i| {
            (
                i.smooth_scroll_delta,
                i.zoom_delta(),
                i.pointer.latest_pos(),
            )
        });
        let speed = ui.ctx().options(|o| o.input_options.scroll_zoom_speed);
        let factor = pinch * (wheel.y * speed).exp();
        pan.x += wheel.x;
        if factor != 1.0
            && let Some(p) = pointer
        {
            zoom_at(&mut pan, &mut zoom, p - canvas.min, factor, whole);
        }
    }
    let scale = zoom * base;
    let graph_at = |pan: Vec2, scale: f32, p: Pos2| (p - canvas.min - pan) / scale;

    // A drag on a box moves the box, on empty space the picture, and with
    // Ctrl or **Zoom to area** it draws the rectangle to zoom to.
    if response.drag_started() {
        let (from, mods) = ui.input(|i| (i.pointer.press_origin(), i.modifiers));
        let on = from.and_then(|p| {
            let at = graph_at(pan, scale, p);
            graph.box_at(at.x, at.y)
        });
        tab.json_graph.grab = Some(match (from, on) {
            (Some(from), _) if area_mode || mods.command => Grab::Area { from, to: from },
            (_, Some(b)) => Grab::Box {
                path: graph.boxes[b].path.clone(),
                alone: mods.shift,
            },
            _ => Grab::Picture,
        });
    }
    let state = &mut tab.json_graph;
    if response.dragged() {
        let delta = response.drag_delta();
        match &mut state.grab {
            Some(Grab::Area { to, .. }) => *to = response.interact_pointer_pos().unwrap_or(*to),
            Some(Grab::Box { path, alone }) => {
                if let Some(b) = graph.boxes.iter().position(|n| n.path == *path) {
                    let by = delta / scale;
                    graph.move_box(b, (by.x, by.y), *alone);
                    *state.moved.entry(path.clone()).or_default() += by;
                    // The boxes it opens stay put, also once it is built again.
                    let children = graph
                        .boxes
                        .iter()
                        .filter(|n| n.parent.is_some_and(|p| p.0 == b));
                    if *alone {
                        for child in children {
                            *state.moved.entry(child.path.clone()).or_default() -= by;
                        }
                    }
                }
            }
            _ => pan += delta,
        }
    }
    if response.drag_stopped()
        && let Some(Grab::Area { from, to }) = state.grab.take()
    {
        let area = Rect::from_two_pos(from, to);
        if area.width().min(area.height()) >= SMALLEST_AREA {
            let factor = (canvas.size() / area.size()).min_elem();
            let middle = graph_at(pan, scale, area.center()) * scale;
            pan = canvas.size() / 2.0 - middle;
            zoom_at(&mut pan, &mut zoom, canvas.size() / 2.0, factor, whole);
        }
        state.area_mode = false;
    }
    if !response.dragged() {
        state.grab = None;
    }
    let scale = zoom * base;

    // What the pointer is on: box, row, and whether it is the key.
    let hit = |graph: &Graph, pan: Vec2, scale: f32, p: Pos2| {
        let at = graph_at(pan, scale, p);
        let (b, r) = graph.row_at(at.x, at.y)?;
        Some((b, r, at.x < graph.boxes[b].value_x()))
    };
    if response.clicked()
        && let Some((b, r, on_key)) = response
            .interact_pointer_pos()
            .and_then(|p| hit(&graph, pan, scale, p))
    {
        let node = &graph.boxes[b];
        let row = &node.rows[r];
        if response.double_clicked() && !readonly {
            match &row.cell {
                _ if on_key && !row.is_index => {
                    close_value_field(tab);
                    tab.tree_key_edit_path = Some(row.path.clone());
                    tab.tree_key_edit_buffer = row.key.clone();
                }
                Cell::Leaf(value) if !on_key => {
                    close_key_field(tab);
                    tab.json_edit_path = Some(row.path.clone());
                    tab.json_edit_buffer = leaf_edit_text(value);
                }
                _ => {}
            }
        }
        let changed = match &row.cell {
            Cell::More(_) => {
                let shown = node.rows.len() - 1;
                let more = shown.saturating_add(items.max(1));
                tab.json_graph.more.insert(row.path.clone(), more);
                true
            }
            _ if row.opens() => {
                // A hidden box comes back as it was; any other row opens or
                // folds its box.
                let back = tab.json_graph.hidden.remove(&row.path)
                    && tab.json_tree_expanded.contains(&row.path);
                if !back && !tab.json_tree_expanded.remove(&row.path) {
                    tab.json_tree_expanded.insert(row.path.clone());
                }
                true
            }
            _ => false,
        };
        if changed {
            let (path, old) = (node.path.clone(), egui::vec2(node.x, node.row_y(r)));
            tab.tree_changed();
            graph = build(ui, tab, kind, items);
            // The row that was clicked stays where it is, whatever moved.
            if let Some(node) = graph.boxes.iter().find(|b| b.path == path) {
                pan += (old - egui::vec2(node.x, node.row_y(r))) * scale;
            }
        }
    }

    let matches = search(tab, &graph);
    let mut scale = scale;
    if let Some((b, r)) = matches.jump {
        let node = &graph.boxes[b];
        zoom = zoom.max(READABLE / FONT / base);
        scale = zoom * base;
        let at = egui::vec2(node.x + node.w / 2.0, node.row_y(r) + ROW_H / 2.0);
        pan = canvas.size() / 2.0 - at * scale;
    }

    // Never out of sight altogether, or there would be nothing left to drag.
    let shown = size(&graph) * scale;
    let edge = Vec2::splat(20.0);
    let from = corner(&graph) * scale;
    pan = (pan + from).max(edge - shown).min(canvas.size() - edge) - from;

    let colors = ThemeColors::for_mode(theme_mode);
    let over = response
        .hover_pos()
        .filter(|_| !response.dragged())
        .and_then(|p| hit(&graph, pan, scale, p));
    paint(ui, canvas, &graph, (pan, scale), &colors, &matches, over);
    if let Some(Grab::Area { from, to }) = &tab.json_graph.grab {
        let area = Rect::from_two_pos(*from, *to);
        let painter = ui.painter_at(canvas);
        painter.rect(
            area,
            0.0,
            colors.accent.gamma_multiply(0.15),
            Stroke::new(1.0_f32, colors.accent),
            egui::StrokeKind::Inside,
        );
    }

    let cursor = match &tab.json_graph.grab {
        Some(Grab::Area { .. }) => Some(egui::CursorIcon::Crosshair),
        Some(Grab::Box { .. } | Grab::Picture) => Some(egui::CursorIcon::Grabbing),
        None if tab.json_graph.area_mode || ui.input(|i| i.modifiers.command) => {
            Some(egui::CursorIcon::Crosshair)
        }
        _ => None,
    };
    if let Some(cursor) = cursor {
        response = response.on_hover_cursor(cursor);
    } else if let Some((b, r, _)) = over {
        let row = &graph.boxes[b].rows[r];
        let more = matches!(row.cell, Cell::More(_));
        response = response.on_hover_cursor(if more || row.opens() {
            egui::CursorIcon::PointingHand
        } else {
            egui::CursorIcon::Grab
        });
        if more {
            response = response.on_hover_text_at_pointer(t("graph.more_hint"));
        } else if row.is_cut() {
            response = response.on_hover_text_at_pointer(whole_text(row));
        }
    }

    let committed = edit_field(ui, tab, kind, &graph, |p| to_screen(canvas, pan, scale, p));
    let pick = context_menu(ui, &response, tab, kind, &graph, |p| {
        let at = graph_at(pan, scale, p);
        graph.box_at(at.x, at.y)
    });

    let export = export_as.and_then(|ext| save_as(tab, &graph, theme_mode, ext));
    let state = &mut tab.json_graph;
    state.pan = pan;
    state.zoom = zoom;
    let rebuild = committed || pick.is_some();
    match pick {
        Some(Pick::Branch(path, caption)) => {
            state.branch = Some((path, caption));
            state.zoom = 0.0;
        }
        Some(Pick::Hide(path)) => {
            state.hidden.insert(path);
        }
        None => {}
    }
    if rebuild {
        // Show the new value or the new picture at once.
        tab.tree_changed();
        ui.ctx().request_repaint();
    } else {
        tab.json_graph.built = Some(Built {
            graph,
            limit: items,
            language,
        });
    }
    export
}

/// An object or a list: something that is a box of its own.
fn opens(value: &serde_json::Value) -> bool {
    value.is_object() || value.is_array()
}

/// The right-click menu: the branch of the box under the pointer, and copy.
/// Ctrl+C copies too while no field is open and no text is marked.
fn context_menu(
    ui: &egui::Ui,
    response: &egui::Response,
    tab: &mut TabState,
    kind: TreeKind,
    graph: &Graph,
    box_at: impl Fn(Pos2) -> Option<usize>,
) -> Option<Pick> {
    if response.secondary_clicked() {
        let on = response.interact_pointer_pos().and_then(box_at);
        tab.json_graph.menu_box = on.map(|b| graph.boxes[b].path.clone());
    }
    let mut pick = None;
    let target = tab.json_graph.menu_box.as_ref().and_then(|path| {
        let b = graph.boxes.iter().position(|n| n.path == *path)?;
        Some((b, &graph.boxes[b]))
    });
    response.context_menu(|ui| {
        let why = match target {
            None => Some(t("greyed.graph_no_box")),
            Some((0, _)) => Some(t("greyed.graph_first_box")),
            Some(_) => None,
        };
        let only = t("graph.only_branch");
        if menu_entry(ui, &only, &t("graph.only_branch_hint"), why.as_deref())
            && let Some((_, node)) = target
        {
            pick = Some(Pick::Branch(node.path.clone(), node.caption.clone()));
            ui.close();
        }
        let hide = t("graph.hide_branch");
        if menu_entry(ui, &hide, &t("graph.hide_branch_hint"), why.as_deref())
            && let Some((_, node)) = target
        {
            pick = Some(Pick::Hide(node.path.clone()));
            ui.close();
        }
        ui.separator();
        kind.copy_entry(ui, tab);
    });
    kind.copy_on_ctrl_c(ui, tab);
    pick
}

fn build(ui: &egui::Ui, tab: &TabState, kind: TreeKind, items: usize) -> Graph {
    let Some(doc) = kind.value(tab) else {
        return Graph::default();
    };
    let state = &tab.json_graph;
    let root = match &state.branch {
        Some((path, caption)) => match value_at(doc, path).filter(|v| opens(v)) {
            Some(value) => (value, path.as_str(), caption.clone()),
            None => (doc, "", String::new()),
        },
        None => (doc, "", String::new()),
    };
    let open = if state.hidden.is_empty() {
        Cow::Borrowed(&tab.json_tree_expanded)
    } else {
        Cow::Owned(&tab.json_tree_expanded - &state.hidden)
    };
    let font = FontId::monospace(FONT);
    let mut graph = ui.fonts_mut(|fonts| {
        let fonts = RefCell::new(fonts);
        Graph::branch(
            root,
            &open,
            &|path| {
                let more = state.more.get(path).copied();
                more.unwrap_or(0).max(items.max(1))
            },
            &|c| fonts.borrow_mut().glyph_width(&font, c),
        )
    });
    graph.shift(&|path| state.moved.get(path).map(|v| (v.x, v.y)));
    graph
}

/// The search's matches among the rows shown, as box and row.
struct Matches {
    all: HashSet<(usize, usize)>,
    current: Option<(usize, usize)>,
    /// A match that was just stepped to, to be brought into view.
    jump: Option<(usize, usize)>,
}

/// The same rule as the tree: a key or a simple value that holds the text.
fn search(tab: &mut TabState, graph: &Graph) -> Matches {
    let found: Vec<(usize, usize)> = match tab.highlight_matcher() {
        Some(m) => graph
            .boxes
            .iter()
            .enumerate()
            .flat_map(|(b, node)| {
                node.rows
                    .iter()
                    .enumerate()
                    .map(move |(r, row)| (b, r, row))
            })
            .filter(|(_, _, row)| {
                m.matches(&row.key)
                    || matches!(&row.cell, Cell::Leaf(v) if m.matches(&leaf_edit_text(v)))
            })
            .map(|(b, r, _)| (b, r))
            .collect(),
        None => Vec::new(),
    };
    let nav = &mut tab.search_nav;
    let n = found.len();
    nav.match_count = n;
    if nav.current >= n {
        nav.current = 0;
    }
    let step = nav.pending_jump.take().filter(|_| n > 0);
    if let Some(dir) = step {
        nav.current = match dir {
            NavDir::Next => (nav.current + 1) % n,
            NavDir::Prev => (nav.current + n - 1) % n,
        };
    }
    let current = found.get(nav.current).copied();
    Matches {
        all: found.into_iter().collect(),
        current,
        jump: current.filter(|_| step.is_some()),
    }
}

fn paint(
    ui: &egui::Ui,
    canvas: Rect,
    graph: &Graph,
    (pan, scale): (Vec2, f32),
    colors: &ThemeColors,
    matches: &Matches,
    over: Option<(usize, usize, bool)>,
) {
    let painter = ui.painter_at(canvas);
    let at = |p| to_screen(canvas, pan, scale, p);
    let value = value_colour(colors);
    let palette = palette(colors, &value);
    let colour = |[r, g, b, a]: [u8; 4]| Color32::from_rgba_unmultiplied(r, g, b, a);

    for i in 0..graph.boxes.len() {
        if let Some(points) = graph.line_to(i) {
            let points = points.map(at);
            if Rect::from_points(&points).intersects(canvas) {
                painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
                    points,
                    false,
                    Color32::TRANSPARENT,
                    Stroke::new(1.0_f32, colour(palette.line)),
                ));
            }
        }
    }

    // Half a point at a time: every size of text is kept in the font texture.
    let size = (FONT * scale * 2.0).round() / 2.0;
    let font = FontId::monospace(size);
    let (found, found_now) = highlight_colors(colors);
    for (b, node) in graph.boxes.iter().enumerate() {
        let rect = Rect::from_min_max(at((node.x, node.y)), at((node.x + node.w, node.y + node.h)));
        let with_caption = Rect::from_min_max(at((node.x, node.y - CAPTION_H)), rect.max);
        if !with_caption.intersects(canvas) {
            continue;
        }
        painter.rect(
            rect,
            4.0 * scale,
            colour(palette.fill),
            Stroke::new(1.0_f32, colour(palette.stroke)),
            egui::StrokeKind::Inside,
        );
        let readable = size >= SMALLEST_TEXT;
        let text = |x: f32, y: f32, align: Align2, text: &str, c: [u8; 4]| {
            if readable && !text.is_empty() {
                painter.text(at((x, y)), align, text, font.clone(), colour(c));
            }
        };
        text(
            node.x,
            node.y - CAPTION_H / 2.0,
            Align2::LEFT_CENTER,
            &node.caption,
            palette.weak,
        );
        // Only the rows in sight: with the limit off a box can hold them all.
        let row_at = |y: f32| ((y - rect.min.y) / scale - PAD) / ROW_H;
        let first = row_at(canvas.min.y).max(0.0) as usize;
        let last = (row_at(canvas.max.y).max(0.0) as usize + 1).min(node.rows.len());
        for (r, row) in node.rows.iter().enumerate().take(last).skip(first) {
            let y = node.row_y(r);
            let behind = if matches.current == Some((b, r)) {
                Some(found_now)
            } else if matches.all.contains(&(b, r)) {
                Some(found)
            } else {
                over.filter(|&(ob, or, _)| (ob, or) == (b, r))
                    .map(|_| colors.bg_hover)
            };
            if let Some(fill) = behind {
                let band = Rect::from_min_max(
                    at((node.x + 1.0, y)),
                    at((node.x + node.w - 1.0, y + ROW_H)),
                );
                painter.rect_filled(band, 0.0, fill);
            }
            let (key, value) = row.colours(&palette);
            let mid = y + ROW_H / 2.0;
            text(node.x + PAD, mid, Align2::LEFT_CENTER, &row.key_text, key);
            text(
                node.value_x(),
                mid,
                Align2::LEFT_CENTER,
                &row.value_text,
                value,
            );
            if row.opens() {
                let mark = if matches!(row.cell, Cell::Nested { open: true, .. }) {
                    "-"
                } else {
                    "+"
                };
                let x = node.x + node.w - PAD / 2.0 - MARK_W / 2.0;
                text(x, mid, Align2::CENTER_CENTER, mark, palette.key);
            }
        }
    }
}

fn value_colour(colors: &ThemeColors) -> impl Fn(&serde_json::Value) -> [u8; 4] {
    |v| json_value_color(v, colors).to_srgba_unmultiplied()
}

/// The colours of the picture, on screen and in an export.
fn palette<'a>(
    colors: &ThemeColors,
    value: &'a dyn Fn(&serde_json::Value) -> [u8; 4],
) -> Colours<'a> {
    Colours {
        background: colors.bg_primary.to_srgba_unmultiplied(),
        fill: colors.bg_secondary.to_srgba_unmultiplied(),
        stroke: colors.border.to_srgba_unmultiplied(),
        line: colors.text_muted.to_srgba_unmultiplied(),
        key: colors.accent.to_srgba_unmultiplied(),
        weak: colors.text_muted.to_srgba_unmultiplied(),
        value,
    }
}

/// A row as the document has it, for the hover over one that was cut.
fn whole_text(row: &Row) -> String {
    let value = match &row.cell {
        Cell::Leaf(v) => leaf_text(v),
        _ => row.value_text.clone(),
    };
    let text = format!("{}\n{value}", row.key);
    match text.char_indices().nth(HOVER_MAX) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text,
    }
}

/// The open field over its row. True when the document was changed.
fn edit_field(
    ui: &mut egui::Ui,
    tab: &mut TabState,
    kind: TreeKind,
    graph: &Graph,
    at: impl Fn((f32, f32)) -> Pos2,
) -> bool {
    let on_key = tab.tree_key_edit_path.is_some();
    let Some(path) = tab
        .tree_key_edit_path
        .as_ref()
        .or(tab.json_edit_path.as_ref())
    else {
        return false;
    };
    let place = graph.boxes.iter().find_map(|b| {
        let same = |r: &Row| r.path == *path && !matches!(r.cell, Cell::More(_));
        Some((b, b.rows.iter().position(same)?))
    });
    let Some((node, row)) = place else {
        // Its box was folded: an Enter would write into a row nobody sees.
        close_value_field(tab);
        close_key_field(tab);
        return false;
    };
    let y = node.row_y(row);
    let (left, right) = if on_key {
        (node.x + PAD, node.value_x())
    } else {
        (node.value_x(), node.x + node.w)
    };
    let (from, to) = (at((left, y)), at((right, y + ROW_H)));
    let width = (to.x - from.x).max(200.0);
    let id = canvas_id(tab).with("field");
    // Zoomed far out the field would be too small to type in.
    let font = FontId::monospace(((to.y - from.y) / ROW_H * FONT).max(11.0));
    let buffer = if on_key {
        &mut tab.tree_key_edit_buffer
    } else {
        &mut tab.json_edit_buffer
    };
    let height = font.size + 10.0;
    let rect = Rect::from_min_size(
        egui::pos2(from.x, (from.y + to.y - height) / 2.0),
        egui::vec2(width, height),
    );
    let mut field_ui = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect));
    let field = field_ui.add_sized(
        rect.size(),
        egui::TextEdit::singleline(buffer).id(id).font(font),
    );
    if !field.has_focus() && !field.gained_focus() {
        field.request_focus();
    }

    let (cancel, commit) = ui.input(|i| {
        (
            i.key_pressed(egui::Key::Escape),
            i.key_pressed(egui::Key::Enter),
        )
    });
    if cancel {
        close_value_field(tab);
        close_key_field(tab);
    } else if commit && on_key {
        kind.commit_key(tab);
    } else if commit {
        kind.commit_value(tab);
    }
    commit && !cancel
}

/// A picture on its way to a file, kept in `OctaApp::graph_exports`.
pub(crate) struct GraphExport {
    tab: TabId,
    path: PathBuf,
    task: ServerTask<()>,
}

impl GraphExport {
    pub(crate) fn file_name(&self) -> String {
        let name = self.path.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }
}

/// Write the whole picture to `path` as the kind of file `ext` names. The
/// drawing is quick and done here. Setting its text as a PDF or a PNG takes
/// seconds for a big graph and runs on a worker.
fn start_export(
    tab: TabId,
    graph: &Graph,
    theme_mode: ThemeMode,
    ext: &str,
    path: PathBuf,
) -> Result<GraphExport, String> {
    let colors = ThemeColors::for_mode(theme_mode);
    let value = value_colour(&colors);
    let palette = palette(&colors, &value);
    let svg = |max_side| graph.to_svg(&palette, max_side);
    let render: Box<dyn FnOnce() -> Result<Vec<u8>, String> + Send> = match ext {
        "pdf" => {
            let svg = svg(PDF_MAX_SIDE);
            Box::new(move || chart_export::to_pdf(&svg))
        }
        "png" => {
            let pixels = graph.width * graph.height;
            let scale = [2.0_f32, 1.0]
                .into_iter()
                .find(|s| pixels * s * s <= PNG_MAX_PIXELS)
                .ok_or_else(|| t("graph.png_too_large"))?;
            let svg = svg(f32::INFINITY);
            Box::new(move || chart_export::to_png(&svg, scale))
        }
        _ => {
            let svg = svg(f32::INFINITY);
            Box::new(move || Ok(svg.into_bytes()))
        }
    };
    let target = path.clone();
    let task = spawn_local_fallible(move || {
        let bytes = render().map_err(anyhow::Error::msg)?;
        std::fs::write(&target, bytes).with_context(|| target.display().to_string())
    });
    Ok(GraphExport { tab, path, task })
}

/// Ask where to and start writing. `None` when the question was cancelled or
/// the picture cannot be written at all, which the tab's banner then says.
fn save_as(
    tab: &mut TabState,
    graph: &Graph,
    theme_mode: ThemeMode,
    ext: &str,
) -> Option<GraphExport> {
    let name = tab
        .table
        .source_path
        .as_deref()
        .and_then(|p| std::path::Path::new(p).file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "graph".to_string());
    let path = rfd::FileDialog::new()
        .set_title(t("view_menu.graph"))
        .add_filter(ext.to_uppercase(), &[ext])
        .set_file_name(format!("{name}.{ext}"))
        .save_file()?;
    match start_export(tab.id, graph, theme_mode, ext, path) {
        Ok(job) => Some(job),
        Err(e) => {
            tab.parse_error_banner = Some(e);
            None
        }
    }
}

impl OctaApp {
    /// Once per frame: report every picture that was written. A failure goes
    /// into its tab's banner, where it stays and can be copied.
    pub(crate) fn poll_graph_exports(&mut self, ctx: &egui::Context) {
        let (tabs, status) = (&mut self.tabs, &mut self.status_message);
        self.graph_exports.retain(|job| {
            let Some(outcome) = job.task.poll_result() else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return true;
            };
            let note = match outcome {
                Ok(()) => {
                    t("relmap.export_done").replace("{path}", &job.path.display().to_string())
                }
                Err(e) => match tabs.iter_mut().find(|tab| tab.id == job.tab) {
                    Some(tab) => {
                        tab.parse_error_banner = Some(e);
                        return false;
                    }
                    None => t("msg.save_failed").replace("{error}", &e),
                },
            };
            *status = Some((note, std::time::Instant::now()));
            false
        });
    }
}

#[cfg(test)]
#[path = "json_graph_tests.rs"]
mod tests;
