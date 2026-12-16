//! Where the words are on a page, and which of them make one cell.
//!
//! `ocrs` finds words by shrinking a whole page to 600 x 800 pixels and reads
//! a whole row of a table as one line. Both lose tables: on a full page at
//! 300 dpi small print is gone after the shrinking, and where a word ends
//! inside a wide gap is a guess of the reading model. So Octa finds the words
//! at the size the model is good at, tile by tile, and hands it one cell at
//! a time to read. A page that was scanned askew is straightened first.

use anyhow::Result;
use image::GrayImage;
use image::imageops::{self, FilterType};
use ocrs::{ImageSource, OcrEngine};

/// The detection model's fixed input.
const TILE: (u32, u32) = (600, 800);
/// Pixels at a tile's edge whose answer is taken from its neighbour.
const EDGE: u32 = 24;
/// The print height, in pixels, the detection model is best at.
const PRINT: f32 = 24.0;
/// The most tiles one page is worth: an A4 page at 300 dpi takes about 12.
const MAX_TILES: u32 = 48;
/// A picture's longer side is shrunk to this before it is read.
const MAX_SIDE: u32 = 5000;
/// The model marks the inside of a word; its box is this much larger.
const GROW: f32 = 3.0;

/// A word's box in picture pixels, y downwards.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Area {
    pub fn width(&self) -> f32 {
        self.right - self.left
    }

    pub fn height(&self) -> f32 {
        self.bottom - self.top
    }

    fn middle(&self) -> f32 {
        (self.top + self.bottom) / 2.0
    }
}

/// `img` with the page upright, and the boxes of all words on it.
pub fn find(engine: &OcrEngine, img: &GrayImage) -> Result<(GrayImage, Vec<Area>)> {
    // ponytail: A4 at 430 dpi. Tile a larger drawing at its full size if
    // print on one that big ever comes out unread.
    let long = img.width().max(img.height());
    let mut img = if long > MAX_SIDE {
        let size = |n: u32| (n * MAX_SIDE / long).max(1);
        imageops::resize(
            img,
            size(img.width()),
            size(img.height()),
            FilterType::Triangle,
        )
    } else {
        img.clone()
    };
    let mut rough = mask(engine, &img, whole(&img))?;
    let k = lean(&rough);
    if k.abs() > 0.002 {
        img = straighten(&img, k);
        rough = mask(engine, &img, whole(&img))?;
    }
    let rough = words(rough);
    let print = print_height(&rough);
    if rough.is_empty() {
        return Ok((img, rough));
    }
    let ruled = erase_rules(&mut img, print);
    let k = (PRINT / print).clamp(whole(&img), 1.0);
    if k <= whole(&img) * 1.2 && !ruled {
        return Ok((img, rough));
    }
    // Never more tiles than a page is worth.
    let (w, h) = img.dimensions();
    let most = ((MAX_TILES * TILE.0 * TILE.1) as f32 / (w as f32 * h as f32)).sqrt();
    let found = words(mask(engine, &img, k.min(most))?);
    Ok((img, found))
}

/// The scale at which a page fits one tile.
fn whole(img: &GrayImage) -> f32 {
    let (w, h) = img.dimensions();
    (TILE.0 as f32 / w as f32)
        .min(TILE.1 as f32 / h as f32)
        .min(1.0)
}

/// A page at scale `k`, and which of its pixels are text.
struct Mask {
    page: GrayImage,
    k: f32,
    text: Vec<bool>,
}

fn mask(engine: &OcrEngine, img: &GrayImage, k: f32) -> Result<Mask> {
    let size = |n: u32| ((n as f32 * k).round() as u32).max(1);
    let (w, h) = (size(img.width()), size(img.height()));
    // Averaged, not sampled: thin strokes survive and noise does not.
    let page = if k < 1.0 {
        imageops::resize(img, w, h, FilterType::Triangle)
    } else {
        img.clone()
    };
    let mut text = vec![false; (w * h) as usize];
    for y0 in starts(h, TILE.1) {
        for x0 in starts(w, TILE.0) {
            let (tw, th) = (TILE.0.min(w - x0), TILE.1.min(h - y0));
            let tile = imageops::crop_imm(&page, x0, y0, tw, th).to_image();
            let input = engine.prepare_input(ImageSource::from_bytes(tile.as_raw(), (tw, th))?)?;
            let found = engine.detect_text_pixels(&input)?;
            // The edge of a tile belongs to its neighbour, if it has one.
            let inner = |from: u32, len: u32, all: u32| {
                let a = if from > 0 { EDGE } else { 0 };
                let b = if from + len < all { len - EDGE } else { len };
                a..b
            };
            for y in inner(y0, th, h) {
                for x in inner(x0, tw, w) {
                    if found[[y as usize, x as usize]] > engine.detection_threshold() {
                        text[((y0 + y) * w + x0 + x) as usize] = true;
                    }
                }
            }
        }
    }
    Ok(Mask { page, k, text })
}

/// The words of a mask, in the pixels of the picture it was made from.
/// Marks far fainter or smaller than the page's print are dirt or paper
/// grain, and a speck between two columns would become a column of its own.
fn words(mut mask: Mask) -> Vec<Area> {
    let (w, h) = mask.page.dimensions();
    let mut found: Vec<(Area, f32)> = boxes(&mut mask.text, w as usize)
        .into_iter()
        .map(|a| {
            let a = Area {
                left: (a.left - GROW).max(0.0),
                top: (a.top - GROW).max(0.0),
                right: (a.right + GROW).min(w as f32),
                bottom: (a.bottom + GROW).min(h as f32),
            };
            (a, contrast(&mask.page, &a))
        })
        .collect();
    let usual = weighted_median(found.iter().map(|(a, c)| (*c, a.width())));
    found.retain(|(_, c)| *c >= 0.3 * usual);
    let mut words: Vec<Area> = found.into_iter().map(|(a, _)| a).collect();
    let least = 0.5 * print_height(&words);
    words.retain(|a| a.height() >= least);
    for a in &mut words {
        *a = Area {
            left: a.left / mask.k,
            top: a.top / mask.k,
            right: a.right / mask.k,
            bottom: a.bottom / mask.k,
        };
    }
    words
}

/// How far ink and paper are apart inside a box.
fn contrast(page: &GrayImage, a: &Area) -> f32 {
    let mut v: Vec<u8> = imageops::crop_imm(
        page,
        a.left as u32,
        a.top as u32,
        a.width() as u32,
        a.height() as u32,
    )
    .to_image()
    .into_raw();
    v.sort_unstable();
    let at = |share: usize| v.get(v.len() * share / 100).copied().unwrap_or(0);
    f32::from(at(95)) - f32::from(at(5))
}

/// Where the tiles of a side start, so neighbours share two edges.
fn starts(len: u32, tile: u32) -> Vec<u32> {
    if len <= tile {
        return vec![0];
    }
    let n = (len - tile).div_ceil(tile - 2 * EDGE);
    (0..=n).map(|i| (len - tile) * i / n).collect()
}

/// The bounding boxes of the connected areas of `text`, which is used up.
fn boxes(text: &mut [bool], width: usize) -> Vec<Area> {
    let mut out = Vec::new();
    let mut todo = Vec::new();
    for start in 0..text.len() {
        if !std::mem::take(&mut text[start]) {
            continue;
        }
        todo.push(start);
        let (mut x0, mut x1) = (width, 0);
        let (mut y0, mut y1) = (usize::MAX, 0);
        while let Some(i) = todo.pop() {
            let (x, y) = (i % width, i / width);
            (x0, x1) = (x0.min(x), x1.max(x));
            (y0, y1) = (y0.min(y), y1.max(y));
            let mut step = |ok: bool, j: usize| {
                if ok && text.get_mut(j).is_some_and(std::mem::take) {
                    todo.push(j);
                }
            };
            step(x > 0, i.wrapping_sub(1));
            step(x + 1 < width, i + 1);
            step(y > 0, i.wrapping_sub(width));
            step(true, i + width);
        }
        out.push(Area {
            left: x0 as f32,
            top: y0 as f32,
            right: x1 as f32 + 1.0,
            bottom: y1 as f32 + 1.0,
        });
    }
    out
}

/// The height of the page's print: the median word's, wide words counting
/// for more, so specks cannot outvote the text.
fn print_height(words: &[Area]) -> f32 {
    weighted_median(words.iter().map(|w| (w.height(), w.width())))
}

fn weighted_median(values: impl Iterator<Item = (f32, f32)>) -> f32 {
    let mut v: Vec<(f32, f32)> = values.collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = v.iter().map(|x| x.1).sum::<f32>() / 2.0;
    let mut sum = 0.0;
    for (value, weight) in v {
        sum += weight;
        if sum >= half {
            return value;
        }
    }
    0.0
}

/// How much a page leans: the slope of its lines, up to about five degrees.
/// Along the right slope the text falls into rows with nothing between
/// them, so a count per row is as uneven as it gets.
fn lean(mask: &Mask) -> f32 {
    let w = mask.page.width() as usize;
    let dots: Vec<(f32, f32)> = mask
        .text
        .iter()
        .enumerate()
        .filter(|(i, t)| **t && i % 3 == 0)
        .map(|(i, _)| ((i % w) as f32, (i / w) as f32))
        .collect();
    let uneven = |k: f32| {
        let low = if k > 0.0 { k * w as f32 } else { 0.0 };
        let rows = mask.page.height() as usize + (k.abs() * w as f32) as usize + 2;
        let mut n = vec![0.0f64; rows];
        for (x, y) in &dots {
            n[(y - k * x + low) as usize] += 1.0;
        }
        n.iter().map(|c| c * c).sum::<f64>()
    };
    (-90..=90)
        .map(|i| i as f32 / 1000.0)
        .map(|k| (uneven(k), k))
        // Of equals the smaller slope: an empty page stands straight.
        .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.abs().total_cmp(&a.1.abs())))
        .map_or(0.0, |x| x.1)
}

/// `img` turned so that lines of slope `k` run level, on white.
fn straighten(img: &GrayImage, k: f32) -> GrayImage {
    let (sin, cos) = k.atan().sin_cos();
    let (w, h) = (img.width() as f32, img.height() as f32);
    let (w2, h2) = (w * cos + h * sin.abs(), h * cos + w * sin.abs());
    let at = |x: i64, y: i64| {
        let inside = x >= 0 && y >= 0 && x < w as i64 && y < h as i64;
        f32::from(if inside {
            img.get_pixel(x as u32, y as u32).0[0]
        } else {
            255
        })
    };
    GrayImage::from_fn(w2 as u32, h2 as u32, |x, y| {
        let (x, y) = (x as f32 - w2 / 2.0, y as f32 - h2 / 2.0);
        let sx = x * cos - y * sin + w / 2.0;
        let sy = x * sin + y * cos + h / 2.0;
        let (x0, y0) = (sx.floor(), sy.floor());
        let (fx, fy) = (sx - x0, sy - y0);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let top = at(x0, y0) * (1.0 - fx) + at(x0 + 1, y0) * fx;
        let foot = at(x0, y0 + 1) * (1.0 - fx) + at(x0 + 1, y0 + 1) * fx;
        image::Luma([(top * (1.0 - fy) + foot * fy).round() as u8])
    })
}

/// Paint a table's ruled lines white, and say whether there were any. Where
/// two cross, the model reads a letter, and one in a gap between columns
/// would be a column of its own. A line is dark, much longer than the print
/// is high and much thinner, so a dark heading stays.
fn erase_rules(img: &mut GrayImage, print: f32) -> bool {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let dark: Vec<bool> = img.as_raw().iter().map(|p| *p < 140).collect();
    let runs = |lines: usize, len: usize, at: &dyn Fn(usize, usize) -> usize| {
        let mut out = vec![0u16; dark.len()];
        for line in 0..lines {
            let mut from = 0;
            for i in 0..=len {
                if i < len && dark[at(line, i)] {
                    continue;
                }
                let run = (i - from).min(usize::from(u16::MAX)) as u16;
                for j in from..i {
                    out[at(line, j)] = run;
                }
                from = i + 1;
            }
        }
        out
    };
    let across = runs(h, w, &|y, x| y * w + x);
    let down = runs(w, h, &|x, y| y * w + x);
    let (long, thin) = ((3.0 * print) as u16, (0.3 * print).max(2.0) as u16);
    let mut any = false;
    for (p, (a, d)) in img.iter_mut().zip(across.iter().zip(&down)) {
        if (*a >= long && *d <= thin) || (*d >= long && *a <= thin) {
            *p = 255;
            any = true;
        }
    }
    any
}

/// The words of each cell, left to right: those of one row with no more
/// than a word space between them.
pub fn cells(words: &[Area]) -> Vec<Vec<Area>> {
    let mut words = words.to_vec();
    words.sort_by(|a, b| a.middle().total_cmp(&b.middle()));
    let mut rows: Vec<Vec<Area>> = Vec::new();
    for w in words {
        match rows.last_mut() {
            Some(row)
                if {
                    let middle = row.iter().map(Area::middle).sum::<f32>() / row.len() as f32;
                    (middle - w.middle()).abs() <= 0.4 * w.height().max(row[0].height())
                } =>
            {
                row.push(w)
            }
            _ => rows.push(vec![w]),
        }
    }
    let mut out: Vec<Vec<Area>> = Vec::new();
    for mut row in rows {
        row.sort_by(|a, b| a.left.total_cmp(&b.left));
        let height = weighted_median(row.iter().map(|w| (w.height(), 1.0)));
        let first = out.len();
        for w in row {
            match out[first..].last_mut() {
                Some(cell)
                    if cell
                        .last()
                        .is_some_and(|l| w.left - l.right <= 0.9 * height) =>
                {
                    cell.push(w)
                }
                _ => out.push(vec![w]),
            }
        }
    }
    out
}

/// The box around the words of a cell.
pub fn around(cell: &[Area]) -> Area {
    cell.iter().skip(1).fold(cell[0], |a, b| Area {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    })
}

#[cfg(test)]
#[path = "words_tests.rs"]
mod tests;
