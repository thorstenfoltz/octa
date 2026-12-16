//! The picture behind a scanned PDF page, and the pages of a picture file,
//! as grey images ready for recognition. Pure: no egui, no models.

use std::io::BufReader;
use std::path::Path;

use anyhow::{Result, anyhow, bail};
use image::{GrayImage, Luma};
use pdf_extract::xobject::PdfImage;
use pdf_extract::{Document, Object, ObjectId};

use crate::data::binary_kind::{MAX_IMAGE_BYTES, MAX_IMAGE_SIDE, image_limits};
use crate::i18n::t;

/// What a scanned page's picture became.
#[derive(Debug)]
pub enum PageImage {
    Ready(GrayImage),
    /// A picture Octa cannot decode, named by its kind ("JBIG2").
    Unreadable(String),
}

/// The largest picture on `page`, decoded; `None` when the page has none.
///
/// ponytail: only the largest picture is read. A page stored as several
/// strips loses all but one; stitching them by their placement is the
/// upgrade if real scans do that.
pub fn pdf_page_image(doc: &Document, page: ObjectId) -> Option<PageImage> {
    let images = doc.get_page_images(page).ok()?;
    let img = images
        .iter()
        .filter(|i| i.width > 0 && i.height > 0)
        .max_by_key(|i| i.width.saturating_mul(i.height))?;
    Some(match decode(doc, img) {
        Ok(g) => PageImage::Ready(paper_white(turned(g, page_turn(doc, page)))),
        Err(kind) => PageImage::Unreadable(kind),
    })
}

/// How far a viewer turns the page clockwise, in degrees. A page without
/// its own answer takes its parent's.
fn page_turn(doc: &Document, page: ObjectId) -> i64 {
    let mut node = doc.get_dictionary(page).ok();
    // A damaged file can make a page its own parent.
    for _ in 0..32 {
        let Some(dict) = node else { break };
        if let Ok(turn) = dict.get_deref(b"Rotate", doc).and_then(Object::as_i64) {
            return turn;
        }
        node = doc.get_dict_in_dict(dict, b"Parent").ok();
    }
    0
}

fn turned(g: GrayImage, degrees: i64) -> GrayImage {
    match degrees.rem_euclid(360) {
        90 => image::imageops::rotate90(&g),
        180 => image::imageops::rotate180(&g),
        270 => image::imageops::rotate270(&g),
        _ => g,
    }
}

fn decode(doc: &Document, img: &PdfImage) -> Result<GrayImage, String> {
    let (Ok(w), Ok(h)) = (u32::try_from(img.width), u32::try_from(img.height)) else {
        return Err(t("ocr.too_large"));
    };
    if w > MAX_IMAGE_SIDE || h > MAX_IMAGE_SIDE || u64::from(w) * u64::from(h) > MAX_IMAGE_BYTES {
        return Err(t("ocr.too_large"));
    }
    let filters: Vec<&str> = img.filters.iter().flatten().map(String::as_str).collect();
    match filters.as_slice() {
        ["JBIG2Decode"] => Err("JBIG2".into()),
        ["JPXDecode"] => Err("JPEG 2000".into()),
        ["DCTDecode"] => jpeg(img.content),
        ["CCITTFaxDecode"] => fax(doc, img, w, h),
        _ => raw(doc, img, w, h),
    }
}

fn jpeg(bytes: &[u8]) -> Result<GrayImage, String> {
    let mut r =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Jpeg);
    r.limits(image_limits());
    r.decode()
        .map(|i| i.to_luma8())
        .map_err(|_| "JPEG".to_string())
}

fn fax(doc: &Document, img: &PdfImage, w: u32, h: u32) -> Result<GrayImage, String> {
    let bytes = img.content;
    // One dictionary, or a list of them when the filters are a list.
    let parms = img.origin_dict.get_deref(b"DecodeParms", doc).ok();
    let parms = match parms {
        Some(Object::Array(list)) => list.first().and_then(|o| doc.dereference(o).ok()),
        other => other.map(|o| (None, o)),
    };
    let parms = parms.and_then(|(_, o)| o.as_dict().ok());
    let int = |key: &[u8], default: i64| {
        parms
            .and_then(|p| p.get(key).ok())
            .and_then(|o| o.as_i64().ok())
            .unwrap_or(default)
    };
    let k = int(b"K", 0);
    let (Ok(columns), Ok(rows)) = (
        u16::try_from(int(b"Columns", i64::from(w))),
        u16::try_from(h),
    ) else {
        return Err(t("ocr.too_large"));
    };
    let size = usize::from(columns) * usize::from(rows);
    if size as u64 > MAX_IMAGE_BYTES {
        return Err(t("ocr.too_large"));
    }
    let mut out: Vec<u8> = Vec::with_capacity(size);
    let mut line = |transitions: &[u16]| {
        if out.len() < size {
            out.extend(
                fax::decoder::pels(transitions, columns)
                    .map(|c| if c == fax::Color::Black { 0 } else { 255 }),
            );
        }
    };
    let done = match k {
        k if k < 0 => {
            fax::decoder::decode_g4(bytes.iter().copied(), columns, Some(rows), &mut line)
        }
        0 => fax::decoder::decode_g3(bytes.iter().copied(), &mut line),
        _ => return Err("CCITT".into()),
    };
    if done.is_none() && out.is_empty() {
        return Err("CCITT".into());
    }
    out.resize(size, 255);
    GrayImage::from_raw(u32::from(columns), h, out).ok_or_else(|| "CCITT".to_string())
}

/// Plain pixels, compressed by a filter lopdf undoes (Flate, LZW, ASCII85)
/// or not at all.
///
/// ponytail: an indexed (palette) picture is read as grey levels of its
/// palette numbers. Looking the colours up is the upgrade if scans use it.
fn raw(doc: &Document, img: &PdfImage, w: u32, h: u32) -> Result<GrayImage, String> {
    let bytes = if img.filters.as_ref().is_none_or(Vec::is_empty) {
        img.content.to_vec()
    } else {
        doc.get_object(img.id)
            .and_then(Object::as_stream)
            .and_then(|s| s.decompressed_content())
            .map_err(|_| {
                img.filters
                    .iter()
                    .flatten()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            })?
    };
    let (wu, hu) = (w as usize, h as usize);
    match img.bits_per_component.unwrap_or(8) {
        8 => {
            let pixels: Vec<u8> = match bytes.len() / (wu * hu) {
                1 => bytes[..wu * hu].to_vec(),
                3 => bytes
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .take(wu * hu)
                    .map(|p| rgb_luma(p[0], p[1], p[2]))
                    .collect(),
                4 => bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .take(wu * hu)
                    .map(|p| {
                        // CMYK: ink taken off white.
                        let ink =
                            (u32::from(p[0]) * 30 + u32::from(p[1]) * 59 + u32::from(p[2]) * 11)
                                / 100
                                + u32::from(p[3]);
                        255 - ink.min(255) as u8
                    })
                    .collect(),
                _ => return Err(t("ocr.odd_layout")),
            };
            GrayImage::from_raw(w, h, pixels).ok_or_else(|| t("ocr.odd_layout"))
        }
        1 => {
            let row = wu.div_ceil(8);
            if bytes.len() < row * hu {
                return Err(t("ocr.odd_layout"));
            }
            Ok(GrayImage::from_fn(w, h, |x, y| {
                let byte = bytes[y as usize * row + x as usize / 8];
                Luma([if (byte >> (7 - x % 8)) & 1 == 1 {
                    255
                } else {
                    0
                }])
            }))
        }
        _ => Err(t("ocr.odd_layout")),
    }
}

fn rgb_luma(r: u8, g: u8, b: u8) -> u8 {
    ((u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114) / 1000) as u8
}

/// Recognition expects dark print on light paper. A picture that is mostly
/// dark (a negative, or a scan stored with 0 as white) is turned round.
///
/// ponytail: the mean against middle grey. A page that is mostly a dark
/// photo with a light table in a corner comes out wrong.
fn paper_white(mut g: GrayImage) -> GrayImage {
    let sum: u64 = g.as_raw().iter().map(|&p| u64::from(p)).sum();
    if sum < 128 * g.as_raw().len() as u64 {
        image::imageops::invert(&mut g);
    }
    g
}

pub fn is_tiff(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("tif") || e.eq_ignore_ascii_case("tiff"))
}

fn tiff_decoder(path: &Path) -> Result<tiff::decoder::Decoder<BufReader<std::fs::File>>> {
    let file = std::fs::File::open(path)?;
    let mut limits = tiff::decoder::Limits::default();
    limits.decoding_buffer_size = MAX_IMAGE_BYTES as usize;
    Ok(tiff::decoder::Decoder::new(BufReader::new(file))?.with_limits(limits))
}

/// Pages in a picture file: every page of a TIFF, else one.
pub fn picture_page_count(path: &Path) -> Result<usize> {
    if !is_tiff(path) {
        return Ok(1);
    }
    let mut d = tiff_decoder(path)?;
    let mut n = 1;
    while d.more_images() {
        d.next_image()?;
        n += 1;
    }
    Ok(n)
}

/// Page `index` (from 0) of a picture file, grey, dark print on white.
pub fn picture_page(path: &Path, index: usize) -> Result<GrayImage> {
    let img = if is_tiff(path) {
        tiff_page(path, index)?
    } else {
        let rgba = crate::data::binary_kind::decode_image(&std::fs::read(path)?)?;
        GrayImage::from_fn(rgba.width(), rgba.height(), |x, y| {
            Luma([on_white(&rgba.get_pixel(x, y).0)])
        })
    };
    Ok(paper_white(img))
}

/// A pixel with transparency laid on white paper.
fn on_white(p: &[u8]) -> u8 {
    let a = u32::from(p[3]);
    let l = u32::from(rgb_luma(p[0], p[1], p[2]));
    ((l * a + 255 * (255 - a)) / 255) as u8
}

fn tiff_page(path: &Path, index: usize) -> Result<GrayImage> {
    use tiff::ColorType;
    use tiff::decoder::DecodingResult;
    let mut d = tiff_decoder(path)?;
    d.seek_to_image(index)?;
    let (w, h) = d.dimensions()?;
    if w > MAX_IMAGE_SIDE || h > MAX_IMAGE_SIDE {
        bail!(t("ocr.too_large"));
    }
    let colour = d.colortype()?;
    let (wu, n) = (w as usize, w as usize * h as usize);
    let pixels: Vec<u8> = match (colour, d.read_image()?) {
        (ColorType::Gray(8), DecodingResult::U8(v)) => v,
        (ColorType::Gray(16), DecodingResult::U16(v)) => v.iter().map(|p| (p >> 8) as u8).collect(),
        (ColorType::Gray(1), DecodingResult::U8(v)) => {
            let row = wu.div_ceil(8);
            (0..n)
                .map(|i| {
                    let (x, y) = (i % wu, i / wu);
                    let byte = v.get(y * row + x / 8).copied().unwrap_or(0xFF);
                    if (byte >> (7 - x % 8)) & 1 == 1 {
                        255
                    } else {
                        0
                    }
                })
                .collect()
        }
        (ColorType::RGB(8), DecodingResult::U8(v)) => v
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| rgb_luma(p[0], p[1], p[2]))
            .collect(),
        (ColorType::RGBA(8), DecodingResult::U8(v)) => {
            v.as_chunks::<4>().0.iter().map(|p| on_white(p)).collect()
        }
        (other, _) => bail!("TIFF page {}: colour type {other:?} is not read", index + 1),
    };
    GrayImage::from_raw(w, h, pixels)
        .ok_or_else(|| anyhow!("TIFF page {}: the picture data is short", index + 1))
}

#[cfg(test)]
#[path = "pictures_tests.rs"]
mod tests;
