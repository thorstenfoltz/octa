//! Unit tests for finding words and cells. Included via `#[path]`. None
//! needs the models.

use super::*;

fn area(left: f32, top: f32, right: f32, bottom: f32) -> Area {
    Area {
        left,
        top,
        right,
        bottom,
    }
}

fn white(w: u32, h: u32) -> GrayImage {
    GrayImage::from_pixel(w, h, image::Luma([255]))
}

fn fill(img: &mut GrayImage, left: u32, top: u32, right: u32, bottom: u32) {
    for y in top..bottom {
        for x in left..right {
            img.put_pixel(x, y, image::Luma([0]));
        }
    }
}

#[test]
fn a_row_is_cut_into_cells_at_wide_gaps_only() {
    let words = [
        area(400.0, 2.0, 480.0, 32.0), // the second cell
        area(0.0, 0.0, 60.0, 30.0),    // "New"
        area(70.0, 0.0, 130.0, 30.0),  // "York"
        area(0.0, 60.0, 50.0, 90.0),   // the next row
    ];
    let got: Vec<Area> = cells(&words).iter().map(|c| around(c)).collect();
    assert_eq!(
        got,
        [
            area(0.0, 0.0, 130.0, 30.0),
            area(400.0, 2.0, 480.0, 32.0),
            area(0.0, 60.0, 50.0, 90.0),
        ]
    );
}

#[test]
fn touching_dots_make_one_box() {
    let mut text = vec![false; 20];
    // Width 5: an L shape, and one dot apart from it.
    for i in [0, 5, 10, 11, 12, 9] {
        text[i] = true;
    }
    assert_eq!(
        boxes(&mut text, 5),
        [area(0.0, 0.0, 3.0, 3.0), area(4.0, 1.0, 5.0, 2.0)]
    );
}

#[test]
fn tiles_cover_a_side_and_share_their_edges() {
    assert_eq!(starts(500, 600), [0]);
    assert_eq!(starts(600, 600), [0]);
    for len in [601, 1200, 2480, 3508] {
        let at = starts(len, 600);
        assert_eq!(at[0], 0);
        assert_eq!(at.last().unwrap() + 600, len);
        for pair in at.windows(2) {
            assert!(pair[1] + 2 * EDGE <= pair[0] + 600, "{len}: {at:?}");
        }
    }
}

/// Ten lines of "text" going down to the right by `slope`.
fn leaning(slope: f32) -> Mask {
    let (w, h) = (600u32, 800u32);
    let mut text = vec![false; (w * h) as usize];
    for line in 0..10 {
        for x in 50..550u32 {
            let y = 100.0 + 40.0 * line as f32 + slope * x as f32;
            for dy in 0..10 {
                text[((y as u32 + dy) * w + x) as usize] = true;
            }
        }
    }
    Mask {
        page: white(w, h),
        k: 1.0,
        text,
    }
}

#[test]
fn the_lean_of_a_page_is_measured() {
    for slope in [0.0, 0.02, -0.035, 0.07] {
        let got = lean(&leaning(slope));
        assert!((got - slope).abs() <= 0.002, "{slope}: {got}");
    }
    let empty = Mask {
        page: white(10, 10),
        k: 1.0,
        text: vec![false; 100],
    };
    assert_eq!(lean(&empty), 0.0);
}

#[test]
fn straightening_turns_a_leaning_line_level() {
    let mut img = white(400, 300);
    for x in 20..380u32 {
        let y = 100 + (x as f32 * 0.05) as u32;
        fill(&mut img, x, y, x + 1, y + 4);
    }
    let level = straighten(&img, 0.05);
    let dark: Vec<u32> = level
        .enumerate_pixels()
        .filter(|(_, _, p)| p.0[0] < 100)
        .map(|(_, y, _)| y)
        .collect();
    let (low, high) = (dark.iter().min().unwrap(), dark.iter().max().unwrap());
    assert!(high - low <= 6, "{low} to {high}");
    // Nothing of the page is cut off.
    assert!(level.width() >= 400 && level.height() >= 300);
}

#[test]
fn ruled_lines_go_and_letters_and_dark_headings_stay() {
    let mut img = white(600, 400);
    fill(&mut img, 0, 50, 600, 53); // a line across
    fill(&mut img, 300, 0, 303, 400); // a line down
    fill(&mut img, 100, 100, 104, 130); // the stem of a letter
    fill(&mut img, 0, 200, 600, 260); // a dark heading
    assert!(erase_rules(&mut img, 30.0));
    let at = |x, y| img.get_pixel(x, y).0[0];
    assert_eq!(at(200, 51), 255);
    assert_eq!(at(301, 150), 255);
    assert_eq!(at(102, 115), 0);
    assert_eq!(at(200, 230), 0);
    assert!(!erase_rules(&mut white(50, 50), 30.0));
}

#[test]
fn paper_grain_and_specks_are_not_words() {
    let mut page = white(400, 200);
    fill(&mut page, 20, 20, 120, 50); // print
    for x in 200..220 {
        page.put_pixel(x, 30, image::Luma([230])); // grain
    }
    let mut text = vec![false; 400 * 200];
    let mut mark = |l: usize, t: usize, r: usize, b: usize| {
        for y in t..b {
            text[y * 400 + l..y * 400 + r].fill(true);
        }
    };
    mark(22, 22, 118, 48);
    mark(200, 22, 220, 48); // as high as print, but faint
    mark(300, 30, 303, 32); // a speck
    let found = words(Mask { page, k: 1.0, text });
    assert_eq!(found, [area(19.0, 19.0, 121.0, 51.0)]);
}
