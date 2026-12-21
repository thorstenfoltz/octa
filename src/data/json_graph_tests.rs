use std::collections::HashSet;

use serde_json::{Value, json};

use super::*;
use crate::data::json_util::{collect_json_paths, navigate_mut};

/// Every character 7 wide, so a test can say how wide a text is.
fn width(_: char) -> f32 {
    7.0
}

fn all_open(doc: &Value) -> Graph {
    Graph::new(doc, &collect_json_paths(doc, None), &|_| usize::MAX, &width)
}

/// One readable line per row, box by box.
fn lines(graph: &Graph) -> Vec<String> {
    graph
        .boxes
        .iter()
        .flat_map(|b| {
            b.rows
                .iter()
                .map(move |r| format!("{} | {} {}", b.path, r.key_text, r.value_text))
        })
        .collect()
}

#[test]
fn every_object_and_list_is_a_box_and_simple_values_are_its_rows() {
    let doc = json!({"name": "Ada", "age": 36, "home": {"city": "London"}, "tags": ["a", null]});
    let graph = all_open(&doc);
    assert_eq!(
        lines(&graph),
        [
            " | name \"Ada\"",
            " | age 36",
            " | home {} (1 keys)",
            " | tags [] (2 items)",
            "home | city \"London\"",
            "tags | 0 \"a\"",
            "tags | 1 null",
        ]
    );
    // A line runs from the row to the box it opens.
    let parents: Vec<_> = graph.boxes.iter().map(|b| b.parent).collect();
    assert_eq!(parents, [None, Some((0, 2)), Some((0, 3))]);
    let captions: Vec<_> = graph.boxes.iter().map(|b| b.caption.as_str()).collect();
    assert_eq!(captions, ["", "home", "tags"]);
}

#[test]
fn a_box_is_drawn_only_while_it_is_open_and_the_root_always_is() {
    let doc = json!({"a": {"b": {"c": 1}}});
    let boxes = |open: &[&str]| {
        let open: HashSet<String> = open.iter().map(|s| s.to_string()).collect();
        Graph::new(&doc, &open, &|_| usize::MAX, &width)
            .boxes
            .iter()
            .map(|b| b.path.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(boxes(&[]), [""]);
    assert_eq!(boxes(&["", "a"]), ["", "a"]);
    // Open below a folded box: kept for when that one opens, not drawn.
    assert_eq!(boxes(&["", "a.b"]), [""]);
    assert_eq!(boxes(&["", "a", "a.b"]), ["", "a", "a.b"]);
}

/// The path of a row is what an edit uses, so it must name that very value.
#[test]
fn a_rows_path_names_its_value_whatever_the_key_holds() {
    let mut doc = json!({"a.b": {"x[0]": 1}, "a": {"b": 2}});
    let graph = all_open(&doc);
    let path = graph
        .boxes
        .iter()
        .flat_map(|b| &b.rows)
        .find(|r| r.key == "x[0]")
        .expect("the row")
        .path
        .clone();
    *navigate_mut(&mut doc, &path).expect("a path of this document") = json!(9);
    assert_eq!(doc, json!({"a.b": {"x[0]": 9}, "a": {"b": 2}}));
}

#[test]
fn a_long_list_shows_its_first_entries_and_says_how_many_are_left() {
    let doc = json!({"ids": (0..120).map(|i| json!({"id": i})).collect::<Vec<_>>()});
    let open = collect_json_paths(&doc, None);
    let graph = Graph::new(&doc, &open, &|_| 50, &width);
    let list = graph.boxes.iter().find(|b| b.path == "ids").expect("list");
    assert_eq!(list.rows.len(), 51);
    let last = list.rows.last().expect("a last row");
    assert_eq!(last.key_text, "+70");
    assert!(matches!(last.cell, Cell::More(70)), "{:?}", last.cell);
    // The limit holds for the boxes as well as for the rows.
    assert_eq!(graph.boxes.len(), 2 + 50);

    // The next batch of that box alone.
    let more = Graph::new(&doc, &open, &|p| if p == "ids" { 100 } else { 50 }, &width);
    assert_eq!(more.boxes.len(), 2 + 100);
}

#[test]
fn a_document_without_entries_is_one_box_with_one_row() {
    for (doc, want) in [
        (json!(7), " |  7"),
        (json!({}), " |  {} (0 keys)"),
        (json!([]), " |  [] (0 items)"),
    ] {
        assert_eq!(lines(&all_open(&doc)), [want]);
    }
    // An empty value inside has nothing to open, so it gets no box.
    assert_eq!(all_open(&json!({"none": {}})).boxes.len(), 1);
}

#[test]
fn long_text_is_cut_and_the_box_stays_narrow() {
    let long = "x".repeat(5_000);
    let graph = all_open(&json!({ long.clone(): long, "two": "a\nb" }));
    let rows = &graph.boxes[0].rows;
    assert!(rows[0].key_text.ends_with("..."), "{}", rows[0].key_text);
    assert!(rows[0].value_text.ends_with("..."));
    assert!(rows[0].is_cut());
    assert!(graph.boxes[0].w < 600.0, "{}", graph.boxes[0].w);
    // One line per value: a line break would push the next rows apart.
    assert_eq!(rows[1].value_text, "\"a b\"");
    assert!(!all_open(&json!({"a": 1})).boxes[0].rows[0].is_cut());
}

/// A mix of wide, tall, deep and empty branches.
fn uneven() -> Value {
    json!({
        "tall": (0..30).collect::<Vec<_>>(),
        "deep": {"a": {"b": {"c": {"d": [1, {"e": 2}]}}}},
        "many": (0..9).map(|i| json!({"id": i, "in": {"x": [i]}})).collect::<Vec<_>>(),
        "none": {},
        "last": {"k": "v"},
    })
}

#[test]
fn no_two_boxes_overlap_and_children_stand_to_the_right() {
    let graph = all_open(&uneven());
    assert!(graph.boxes.len() > 30);
    for (i, a) in graph.boxes.iter().enumerate() {
        // Its caption sits above a box and must not be covered either.
        let top = |b: &NodeBox| b.y - CAPTION_H;
        for b in &graph.boxes[i + 1..] {
            let apart =
                a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= top(b) || b.y + b.h <= top(a);
            assert!(apart, "{:?} covers {:?}", a.path, b.path);
        }
        if let Some((p, _)) = a.parent {
            let p = &graph.boxes[p];
            assert!(p.x + p.w < a.x, "{:?} is right of {:?}", a.path, p.path);
        }
        assert!(a.x >= graph.left && top(a) >= graph.top);
        assert!(a.x + a.w <= graph.left + graph.width && a.y + a.h <= graph.top + graph.height);
    }
}

#[test]
fn a_box_stands_in_the_middle_of_what_it_opens() {
    let graph = all_open(&json!([{"a": 1}, {"a": 2}, {"a": 3}]));
    let mid = |b: &NodeBox| b.y + b.h / 2.0;
    assert!((mid(&graph.boxes[0]) - mid(&graph.boxes[2])).abs() < CAPTION_H);
}

fn colours(value: &dyn Fn(&Value) -> [u8; 4]) -> Colours<'_> {
    Colours {
        background: [255, 255, 255, 255],
        fill: [250, 250, 250, 255],
        stroke: [100, 100, 100, 255],
        line: [0, 0, 200, 255],
        key: [0, 90, 90, 255],
        weak: [120, 120, 120, 255],
        value,
    }
}

#[test]
fn the_svg_holds_every_open_row_and_escapes_its_text() {
    let graph = all_open(&json!({"a<b": "x & \"y\"", "in": {"c": "\u{1}"}}));
    let svg = graph.to_svg(
        &colours(&|v| {
            if v.is_string() {
                [1, 2, 3, 255]
            } else {
                [9, 9, 9, 255]
            }
        }),
        f32::INFINITY,
    );
    assert!(svg.contains("a&lt;b"), "{svg}");
    assert!(svg.contains("x &amp; &quot;y&quot;"), "{svg}");
    assert!(svg.contains("rgba(1,2,3,1.000)"), "{svg}");
    assert!(!svg.contains('\u{1}'), "no XML reader takes that one");
    // Both writers accept it.
    assert!(crate::data::chart_export::to_png(&svg, 1.0).is_ok());
    assert!(crate::data::chart_export::to_pdf(&svg).is_ok());
}

/// Acrobat opens no page longer than 14,400 points. The drawing keeps its
/// proportions and only the page gets smaller, so nothing is lost.
#[test]
fn a_drawing_longer_than_a_page_may_be_is_scaled_to_fit() {
    let graph = all_open(&json!((0..2_000).collect::<Vec<_>>()));
    assert!(graph.height > 14_400.0);
    let svg = graph.to_svg(&colours(&|_| [0, 0, 0, 255]), 14_400.0);
    assert!(svg.contains("height=\"14400\""), "{}", &svg[..300]);
    assert!(svg.contains(&format!(
        "viewBox=\"{:.0} {:.0} {:.0} {:.0}\"",
        graph.left, graph.top, graph.width, graph.height
    )));
}

#[test]
fn a_point_finds_the_row_under_it() {
    let graph = all_open(&json!({"a": 1, "b": {"c": 2}}));
    assert_eq!(graph.boxes.len(), 2);
    for (bi, b) in graph.boxes.iter().enumerate() {
        for ri in 0..b.rows.len() {
            let y = b.row_y(ri) + ROW_H / 2.0;
            assert_eq!(graph.row_at(b.x + 2.0, y), Some((bi, ri)));
        }
        assert_eq!(graph.row_at(b.x - 2.0, b.y + b.h / 2.0), None);
    }
}

/// The Graph view's **Show only this branch**: the branch is the first box,
/// and its rows still name their places in the whole document, so an edit
/// lands where it belongs.
#[test]
fn a_branch_is_laid_out_from_its_own_box_with_the_documents_paths() {
    let doc = json!({"name": "Ada", "home": {"city": "London", "geo": {"lat": 51}}});
    let open = collect_json_paths(&doc, None);
    let home = &doc["home"];
    let graph = Graph::branch(
        (home, "home", "home".into()),
        &open,
        &|_| usize::MAX,
        &width,
    );
    assert_eq!(
        lines(&graph),
        [
            "home | city \"London\"",
            "home | geo {} (1 keys)",
            "home.geo | lat 51"
        ]
    );
    assert_eq!(graph.boxes[0].caption, "home");
    assert_eq!(graph.boxes[0].parent, None);
    assert_eq!(graph.boxes[1].rows[0].path, "home.geo.lat");
}

#[test]
fn a_moved_box_takes_what_it_opens_along_unless_it_moves_alone() {
    let doc = json!({"a": {"b": {"c": 1}}, "d": 2});
    let graph = || all_open(&doc);
    let at = |g: &Graph| g.boxes.iter().map(|b| (b.x, b.y)).collect::<Vec<_>>();
    let start = at(&graph());

    let mut moved = graph();
    moved.move_box(1, (10.0, 20.0), false);
    let want = [
        start[0],
        (start[1].0 + 10.0, start[1].1 + 20.0),
        (start[2].0 + 10.0, start[2].1 + 20.0),
    ];
    assert_eq!(at(&moved), want);

    let mut alone = graph();
    alone.move_box(1, (10.0, 20.0), true);
    assert_eq!(at(&alone), [start[0], want[1], start[2]]);

    // Offsets by path, as the view keeps them: a box's own and those above.
    let mut shifted = graph();
    shifted.shift(&|path| match path {
        "a" => Some((10.0, 20.0)),
        "a.b" => Some((-10.0, -20.0)),
        _ => None,
    });
    assert_eq!(at(&shifted), [start[0], want[1], start[2]]);
}

/// A box dragged up and left of everything widens the picture that way, so
/// Fit and the export still show all of it.
#[test]
fn the_picture_grows_with_a_box_dragged_past_its_edge() {
    let doc = json!({"a": {"x": 1}});
    let mut graph = all_open(&doc);
    let (w, h) = (graph.width, graph.height);
    graph.move_box(1, (-500.0, -300.0), false);
    let b = &graph.boxes[1];
    assert!(graph.left <= b.x && graph.top <= b.y - CAPTION_H);
    assert!(graph.left < 0.0 && graph.top < 0.0);
    assert!(graph.width > w && graph.height > h);
    let svg = graph.to_svg(&colours(&|_| [0, 0, 0, 255]), f32::INFINITY);
    assert!(
        svg.contains(&format!("viewBox=\"{:.0} {:.0} ", graph.left, graph.top)),
        "{svg}"
    );
    // The box on top is the one a point finds.
    assert_eq!(graph.box_at(b.x + 1.0, b.y + 1.0), Some(1));
}
