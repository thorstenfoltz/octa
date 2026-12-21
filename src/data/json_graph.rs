//! A JSON or YAML document as boxes and lines, the Graph view's picture.
//!
//! Every object and every list is a box, its simple values are the box's
//! rows, and a row holding another object or list leads to that one's own box
//! on the right. This module says which boxes there are, where they stand and
//! what they read; the view paints them and [`Graph::to_svg`] writes them, so
//! an exported box cannot stand anywhere else than the one on screen.

use std::collections::HashSet;
use std::fmt::Write;

use serde_json::Value;

use super::chart_export::escape_xml;
use super::json_util::{child_path, index_path, leaf_text};
use super::pdf_export::Face;
use super::rel_map_export::rgba;
use crate::i18n::t;

/// Height of one row.
pub const ROW_H: f32 = 18.0;
/// Size of the text, set in the monospace face.
pub const FONT: f32 = 12.0;
/// Room inside a box, round its rows.
pub const PAD: f32 = 8.0;
/// Room above a box for the key it belongs to.
pub const CAPTION_H: f32 = 16.0;
/// Room at the right of a row for the `+` / `-` that opens and folds it.
pub const MARK_W: f32 = 16.0;

/// Between the keys and the values of a box.
const KEY_GAP: f32 = 12.0;
/// A longer key or value is cut, so one long text does not push every other
/// box off the screen.
const MAX_KEY: f32 = 180.0;
const MAX_VALUE: f32 = 260.0;
/// Between two columns of boxes, where the lines run.
const GAP_X: f32 = 70.0;
/// Between two boxes of one column.
const GAP_Y: f32 = 14.0;
const MARGIN: f32 = 24.0;

#[derive(Debug, Default)]
pub struct Graph {
    /// A box always comes before the boxes it opens.
    pub boxes: Vec<NodeBox>,
    /// The picture's corner. Not 0 once a box was dragged up or left.
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

/// One object or list.
#[derive(Debug)]
pub struct NodeBox {
    pub path: String,
    /// The key it belongs to, cut to fit. Empty for the document itself.
    pub caption: String,
    pub rows: Vec<Row>,
    /// The box and the row that open this one.
    pub parent: Option<(usize, usize)>,
    /// Width of the key column.
    pub key_w: f32,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug)]
pub struct Row {
    /// Where the value stands in the document, as `json_util` writes paths.
    pub path: String,
    pub key: String,
    /// The key is a position in a list, which has no name to change.
    pub is_index: bool,
    pub cell: Cell,
    /// Key and value as drawn: on one line, and cut to fit.
    pub key_text: String,
    pub value_text: String,
}

#[derive(Debug)]
pub enum Cell {
    Leaf(Value),
    /// An object or list of `count` entries.
    Nested {
        is_object: bool,
        count: usize,
        open: bool,
    },
    /// This many more entries than the limit lets the box show.
    More(usize),
}

/// What the SVG is drawn with, RGBA, taken from the theme on screen.
pub struct Colours<'a> {
    pub background: [u8; 4],
    pub fill: [u8; 4],
    pub stroke: [u8; 4],
    pub line: [u8; 4],
    pub key: [u8; 4],
    pub weak: [u8; 4],
    /// A simple value's colour, by its kind.
    pub value: &'a dyn Fn(&Value) -> [u8; 4],
}

impl Row {
    /// Whether the box shows less than there is.
    pub fn is_cut(&self) -> bool {
        match &self.cell {
            Cell::Leaf(v) => self.key_text != self.key || self.value_text != leaf_text(v),
            Cell::Nested { .. } => self.key_text != self.key,
            Cell::More(_) => false,
        }
    }

    /// The colours of its key and its value. A position in a list is no name,
    /// so it stays in the background.
    pub fn colours(&self, c: &Colours<'_>) -> ([u8; 4], [u8; 4]) {
        let key = if self.is_index { c.weak } else { c.key };
        let value = match &self.cell {
            Cell::Leaf(v) => (c.value)(v),
            _ => c.weak,
        };
        (key, value)
    }

    /// Whether a click opens or folds a box.
    pub fn opens(&self) -> bool {
        matches!(self.cell, Cell::Nested { count, .. } if count > 0)
    }
}

impl NodeBox {
    /// Top of one of its rows.
    pub fn row_y(&self, row: usize) -> f32 {
        self.y + PAD + row as f32 * ROW_H
    }

    /// Where its values start.
    pub fn value_x(&self) -> f32 {
        let gap = if self.key_w > 0.0 { KEY_GAP } else { 0.0 };
        self.x + PAD + self.key_w + gap
    }
}

/// What building needs on every level.
struct Builder<'a> {
    open: &'a HashSet<String>,
    limit: &'a dyn Fn(&str) -> usize,
    char_width: &'a dyn Fn(char) -> f32,
    keys: String,
    items: String,
    boxes: Vec<NodeBox>,
}

impl Builder<'_> {
    // As deep as the document is nested, and both parsers stop at 128 levels.
    fn add(&mut self, value: &Value, path: &str, caption: String, parent: Option<(usize, usize)>) {
        let limit = (self.limit)(path);
        let mut nested: Vec<(usize, &Value)> = Vec::new();
        let mut rows: Vec<Row> = Vec::new();
        let total = match value {
            Value::Object(map) => {
                for (k, v) in map.iter().take(limit) {
                    self.row(&mut rows, &mut nested, (k, false), child_path(path, k), v);
                }
                map.len()
            }
            Value::Array(arr) => {
                for (i, v) in arr.iter().enumerate().take(limit) {
                    let key = (i.to_string(), true);
                    self.row(
                        &mut rows,
                        &mut nested,
                        (&key.0, key.1),
                        index_path(path, i),
                        v,
                    );
                }
                arr.len()
            }
            _ => 0,
        };
        if total > rows.len() {
            let left = total - rows.len();
            rows.push(Row {
                path: path.to_string(),
                key: String::new(),
                is_index: true,
                cell: Cell::More(left),
                key_text: format!("+{left}"),
                value_text: String::new(),
            });
        }
        // A document that is one value, or an empty object or list.
        if rows.is_empty() {
            self.row(&mut rows, &mut nested, ("", true), path.to_string(), value);
        }
        let own = self.boxes.len();
        self.boxes.push(self.sized(path, caption, rows, parent));
        for (row, v) in nested {
            let r = &self.boxes[own].rows[row];
            let (path, key) = (r.path.clone(), r.key_text.clone());
            self.add(v, &path, key, Some((own, row)));
        }
    }

    fn row<'v>(
        &self,
        rows: &mut Vec<Row>,
        nested: &mut Vec<(usize, &'v Value)>,
        (key, is_index): (&str, bool),
        path: String,
        value: &'v Value,
    ) {
        let count = match value {
            Value::Object(m) => Some((true, m.len())),
            Value::Array(a) => Some((false, a.len())),
            _ => None,
        };
        let (cell, text) = match count {
            None => (Cell::Leaf(value.clone()), leaf_text(value)),
            Some((is_object, count)) => {
                let open = count > 0 && self.open.contains(&path);
                if open {
                    nested.push((rows.len(), value));
                }
                let (braces, words) = if is_object {
                    ("{}", &self.keys)
                } else {
                    ("[]", &self.items)
                };
                (
                    Cell::Nested {
                        is_object,
                        count,
                        open,
                    },
                    format!("{braces} {}", words.replace("{n}", &count.to_string())),
                )
            }
        };
        rows.push(Row {
            path,
            key: key.to_string(),
            is_index,
            cell,
            key_text: fit(key, MAX_KEY, self.char_width),
            value_text: fit(&text, MAX_VALUE, self.char_width),
        });
    }

    fn sized(
        &self,
        path: &str,
        caption: String,
        rows: Vec<Row>,
        parent: Option<(usize, usize)>,
    ) -> NodeBox {
        let width = |s: &str| s.chars().map(self.char_width).sum::<f32>();
        let widest = |texts: &mut dyn Iterator<Item = f32>| texts.fold(0.0, f32::max);
        let key_w = widest(&mut rows.iter().map(|r| width(&r.key_text)));
        let value_w = widest(&mut rows.iter().map(|r| width(&r.value_text)));
        let mark = if rows.iter().any(Row::opens) {
            MARK_W
        } else {
            0.0
        };
        let mut node = NodeBox {
            path: path.to_string(),
            h: 2.0 * PAD + rows.len() as f32 * ROW_H,
            rows,
            parent,
            key_w,
            x: 0.0,
            y: 0.0,
            w: 0.0,
            caption,
        };
        node.w = (node.value_x() + value_w + mark + PAD).max(width(&node.caption));
        node
    }
}

impl Graph {
    /// The boxes of `root` that are open, laid out. `open` holds the paths of
    /// the open objects and lists, as the tree keeps them; the root is always
    /// open. `limit` is how many entries the box at a path shows, and
    /// `char_width` measures the monospace face at [`FONT`].
    pub fn new(
        root: &Value,
        open: &HashSet<String>,
        limit: &dyn Fn(&str) -> usize,
        char_width: &dyn Fn(char) -> f32,
    ) -> Self {
        Self::branch((root, "", String::new()), open, limit, char_width)
    }

    /// The same for one branch of a document: `root` is the value at `path`,
    /// drawn as the first box under `caption`. Its rows keep their paths in
    /// the whole document, so an edit lands where it belongs.
    pub fn branch(
        (root, path, caption): (&Value, &str, String),
        open: &HashSet<String>,
        limit: &dyn Fn(&str) -> usize,
        char_width: &dyn Fn(char) -> f32,
    ) -> Self {
        let mut builder = Builder {
            open,
            limit,
            char_width,
            keys: t("views.tree_keys"),
            items: t("views.tree_items"),
            boxes: Vec::new(),
        };
        builder.add(root, path, caption, None);
        let mut graph = Graph {
            boxes: builder.boxes,
            ..Self::default()
        };
        graph.place();
        graph
    }

    /// One column per level, as wide as its widest box. The boxes one box
    /// opens are stacked, and it stands in the middle of them.
    // ponytail: every branch gets a band of its own across all columns, so a
    // short branch beside a tall one leaves empty space. A contour layout
    // (Reingold-Tilford) would close it if anyone minds.
    fn place(&mut self) {
        let n = self.boxes.len();
        let own = |b: &NodeBox| CAPTION_H + b.h + GAP_Y;
        // The height a box needs with everything it opens, and the part of it
        // the opened boxes need.
        let (mut band, mut opened) = (vec![0.0_f32; n], vec![0.0_f32; n]);
        for i in (0..n).rev() {
            band[i] = own(&self.boxes[i]).max(opened[i]);
            if let Some((p, _)) = self.boxes[i].parent {
                opened[p] += band[i];
            }
        }
        let mut level = vec![0_usize; n];
        let mut columns: Vec<f32> = Vec::new();
        // Where the next box it opens starts.
        let mut next = vec![0.0_f32; n];
        for i in 0..n {
            let top = match self.boxes[i].parent {
                Some((p, _)) => {
                    level[i] = level[p] + 1;
                    let top = next[p];
                    next[p] += band[i];
                    top
                }
                None => MARGIN,
            };
            next[i] = top + (band[i] - opened[i]) / 2.0;
            let b = &mut self.boxes[i];
            b.y = top + (band[i] - own(b)) / 2.0 + CAPTION_H;
            if columns.len() <= level[i] {
                columns.push(0.0);
            }
            columns[level[i]] = columns[level[i]].max(b.w);
        }
        let lefts: Vec<f32> = columns
            .iter()
            .scan(MARGIN, |x, w| {
                let left = *x;
                *x += w + GAP_X;
                Some(left)
            })
            .collect();
        for (b, l) in self.boxes.iter_mut().zip(level) {
            b.x = lefts[l];
        }
        self.measure();
    }

    /// The corner and size of the picture: every box with its caption, and a
    /// margin round them.
    fn measure(&mut self) {
        let (mut min, mut max) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for b in &self.boxes {
            min = (min.0.min(b.x), min.1.min(b.y - CAPTION_H));
            max = (max.0.max(b.x + b.w), max.1.max(b.y + b.h));
        }
        if self.boxes.is_empty() {
            (min, max) = ((0.0, 0.0), (0.0, 0.0));
        }
        self.left = min.0 - MARGIN;
        self.top = min.1 - MARGIN;
        self.width = max.0 - min.0 + 2.0 * MARGIN;
        self.height = max.1 - min.1 + 2.0 * MARGIN;
    }

    /// Move every box by its own `offset` and those of the boxes above it, so
    /// a box dragged away takes the boxes it opens along, also ones opened
    /// later.
    pub fn shift(&mut self, offset: &dyn Fn(&str) -> Option<(f32, f32)>) {
        let mut total = vec![(0.0_f32, 0.0_f32); self.boxes.len()];
        for i in 0..self.boxes.len() {
            let above = self.boxes[i].parent.map_or((0.0, 0.0), |(p, _)| total[p]);
            let own = offset(&self.boxes[i].path).unwrap_or_default();
            total[i] = (above.0 + own.0, above.1 + own.1);
            let b = &mut self.boxes[i];
            (b.x, b.y) = (b.x + total[i].0, b.y + total[i].1);
        }
        self.measure();
    }

    /// Move box `i` by `(dx, dy)`, and with it the boxes it opens unless
    /// `alone`.
    pub fn move_box(&mut self, i: usize, (dx, dy): (f32, f32), alone: bool) {
        let mut moving = vec![false; self.boxes.len()];
        moving[i] = true;
        for j in i + 1..self.boxes.len() {
            if let Some((p, _)) = self.boxes[j].parent {
                moving[j] = moving[p] && !alone;
            }
        }
        for (b, _) in self.boxes.iter_mut().zip(moving).filter(|(_, m)| *m) {
            (b.x, b.y) = (b.x + dx, b.y + dy);
        }
        self.measure();
    }

    /// The box at a point, its caption included. The last one drawn wins
    /// where two overlap, as the eye sees it.
    pub fn box_at(&self, x: f32, y: f32) -> Option<usize> {
        self.boxes
            .iter()
            .rposition(|b| x >= b.x && x <= b.x + b.w && y >= b.y - CAPTION_H && y <= b.y + b.h)
    }

    /// The box and row at a point.
    pub fn row_at(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        let i = self.box_at(x, y)?;
        let row = (y - self.boxes[i].y - PAD) / ROW_H;
        (row >= 0.0 && row < self.boxes[i].rows.len() as f32).then_some((i, row as usize))
    }

    /// The line that leads to a box: its two ends and the two points that
    /// bend it, as a cubic Bezier takes them.
    pub fn line_to(&self, child: usize) -> Option<[(f32, f32); 4]> {
        let b = &self.boxes[child];
        let (p, row) = b.parent?;
        let p = &self.boxes[p];
        let from = (p.x + p.w, p.row_y(row) + ROW_H / 2.0);
        let to = (b.x, b.row_y(0) + ROW_H / 2.0);
        let mid = (from.0 + to.0) / 2.0;
        Some([from, (mid, from.1), (mid, to.1), to])
    }

    /// The whole graph as an SVG document, no side longer than `max_side`.
    pub fn to_svg(&self, colours: &Colours<'_>, max_side: f32) -> String {
        let (x, y, w, h) = (self.left, self.top, self.width, self.height);
        let scale = (max_side / w.max(h)).min(1.0);
        let mut out = String::new();
        let _ = write!(
            out,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{:.0}" height="{:.0}" viewBox="{x:.0} {y:.0} {w:.0} {h:.0}" xml:space="preserve" {} font-size="{FONT}"><rect x="{x:.0}" y="{y:.0}" width="{w:.0}" height="{h:.0}" fill="{}"/>"#,
            w * scale,
            h * scale,
            Face::Mono.svg_attrs(),
            rgba(colours.background),
        );
        for i in 0..self.boxes.len() {
            if let Some([a, b, c, d]) = self.line_to(i) {
                let _ = write!(
                    out,
                    r#"<path d="M {:.1} {:.1} C {:.1} {:.1} {:.1} {:.1} {:.1} {:.1}" fill="none" stroke="{}"/>"#,
                    a.0,
                    a.1,
                    b.0,
                    b.1,
                    c.0,
                    c.1,
                    d.0,
                    d.1,
                    rgba(colours.line),
                );
            }
        }
        for b in &self.boxes {
            let _ = write!(
                out,
                r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="4" fill="{}" stroke="{}"/>"#,
                b.x,
                b.y,
                b.w,
                b.h,
                rgba(colours.fill),
                rgba(colours.stroke),
            );
            let mut text = |x: f32, y: f32, colour: [u8; 4], text: &str| {
                if !text.is_empty() {
                    let _ = write!(
                        out,
                        r#"<text x="{x:.1}" y="{y:.1}" fill="{}">{}</text>"#,
                        rgba(colour),
                        escape_xml(text)
                    );
                }
            };
            text(b.x, b.y - 4.0, colours.weak, &b.caption);
            for (i, r) in b.rows.iter().enumerate() {
                // The baseline that puts the text in the middle of its row.
                let y = b.row_y(i) + 13.0;
                let (key, value) = r.colours(colours);
                text(b.x + PAD, y, key, &r.key_text);
                text(b.value_x(), y, value, &r.value_text);
            }
        }
        out.push_str("</svg>");
        out
    }
}

/// `text` on one line, cut with `...` where it would grow wider than `max`.
fn fit(text: &str, max: f32, char_width: &dyn Fn(char) -> f32) -> String {
    let dots = 3.0 * char_width('.');
    let mut out = String::new();
    let mut width = 0.0;
    // The length up to which the dots still fit behind the text.
    let mut keep = 0;
    for ch in text.chars() {
        // A control character is not XML, and a line break leaves the row.
        let ch = match ch {
            '\u{fffe}' | '\u{ffff}' => ' ',
            c if c.is_control() => ' ',
            c => c,
        };
        width += char_width(ch);
        if width > max {
            out.truncate(keep);
            out.push_str("...");
            return out;
        }
        out.push(ch);
        if width + dots <= max {
            keep = out.len();
        }
    }
    out
}

#[cfg(test)]
#[path = "json_graph_tests.rs"]
mod tests;
