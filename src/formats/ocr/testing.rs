//! Pictures and PDFs for tests and samples: a printed table drawn with the
//! bundled Roboto, and scanned PDFs built around any picture. Not a feature.

use std::fmt::Write as _;
use std::io::Cursor;

use image::{GrayImage, Luma};

/// `rows` drawn black on white, 40 px Roboto, columns 360 px apart: a
/// clean print at about 300 dpi.
pub fn table_picture(rows: &[&[&str]]) -> GrayImage {
    let cols = rows.iter().map(|r| r.len()).max().unwrap_or(0) as u32;
    let mut svg = String::new();
    for (r, row) in rows.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            text(
                &mut svg,
                (40 + 360 * c) as f32,
                (90 + 70 * r) as f32,
                40.0,
                cell,
            );
        }
    }
    draw(80 + 360 * cols, 120 + 70 * rows.len() as u32, &svg)
}

/// A whole A4 page at 300 dpi as a scanner sees it: a ruled table under a
/// heading, put on the glass askew by `degrees`, on grainy paper.
pub fn scanned_page(rows: &[Vec<String>], degrees: f32) -> GrayImage {
    let (w, h) = (2480u32, 3508u32);
    let mut svg = format!(r#"<g transform="rotate({degrees} {} {})">"#, w / 2, h / 2);
    text(&mut svg, 250.0, 250.0, 70.0, "Annual report");
    for (r, row) in rows.iter().enumerate() {
        let y = 400.0 + 70.0 * r as f32;
        let _ = write!(svg, r#"<rect x="200" y="{y}" width="2000" height="3"/>"#);
        for (c, cell) in row.iter().enumerate() {
            text(&mut svg, 220.0 + 400.0 * c as f32, y + 50.0, 42.0, cell);
        }
    }
    for c in 0..=rows.first().map_or(0, Vec::len) {
        let _ = write!(
            svg,
            r#"<rect x="{}" y="400" width="3" height="{}"/>"#,
            200 + 400 * c,
            70 * rows.len()
        );
    }
    svg.push_str("</g>");
    let mut img = draw(w, h, &svg);
    let mut seed = 7u32;
    for p in img.pixels_mut() {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let grain = (seed >> 16) as i32 % 51 - 25;
        p.0[0] = (i32::from(p.0[0]) + grain).clamp(0, 255) as u8;
    }
    img
}

fn text(svg: &mut String, x: f32, y: f32, size: f32, text: &str) {
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    let _ = write!(
        svg,
        r#"<text x="{x}" y="{y}" font-family="Roboto" font-size="{size}">{text}</text>"#
    );
}

/// SVG shapes as a grey picture on white.
fn draw(w: u32, h: u32, shapes: &str) -> GrayImage {
    use resvg::{tiny_skia, usvg};
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"><rect width="{w}" height="{h}" fill="white"/>{shapes}</svg>"#
    );
    let mut opt = usvg::Options::default();
    opt.fontdb_mut()
        .load_font_data(crate::fonts::ROBOTO_MEDIUM.to_vec());
    let tree = usvg::Tree::from_str(&svg, &opt).expect("test picture");
    let mut pixmap = tiny_skia::Pixmap::new(w, h).expect("picture size");
    resvg::render(&tree, tiny_skia::Transform::default(), &mut pixmap.as_mut());
    GrayImage::from_fn(w, h, |x, y| {
        let p = pixmap.pixel(x, y).expect("inside");
        Luma([((u32::from(p.red()) + u32::from(p.green()) + u32::from(p.blue())) / 3) as u8])
    })
}

pub fn png(img: &GrayImage) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .expect("png");
    out.into_inner()
}

pub fn jpeg(img: &GrayImage) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(img)
        .expect("jpeg");
    out.into_inner()
}

/// A TIFF with one grey page per picture.
pub fn tiff_pages(pages: &[GrayImage]) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    let mut enc = tiff::encoder::TiffEncoder::new(&mut out).expect("tiff");
    for p in pages {
        enc.write_image::<tiff::encoder::colortype::Gray8>(p.width(), p.height(), p.as_raw())
            .expect("tiff page");
    }
    out.into_inner()
}

/// CCITT Group 4 data of `img`, dark pixels black.
pub fn g4(img: &GrayImage) -> Vec<u8> {
    let mut enc = fax::encoder::Encoder::new(fax::VecWriter::new());
    for row in img.rows() {
        let pels = row.map(|p| {
            if p.0[0] < 128 {
                fax::Color::Black
            } else {
                fax::Color::White
            }
        });
        enc.encode_line(pels, img.width() as u16).expect("g4 line");
    }
    enc.finish().expect("g4").finish()
}

/// One picture as a PDF image, its data already encoded for `filter`.
pub struct TestImage<'a> {
    pub width: u32,
    pub height: u32,
    pub bits: i32,
    pub grey: bool,
    pub filter: Option<pdf_writer::Filter>,
    /// The CCITT `K` (negative is Group 4).
    pub ccitt_k: Option<i32>,
    pub data: &'a [u8],
}

/// One page per picture, each page the picture's size at 300 dpi.
pub fn pdf_of_images(images: &[TestImage]) -> Vec<u8> {
    use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref};
    let (catalog, tree) = (Ref::new(1), Ref::new(2));
    let page_ref = |i: i32| Ref::new(3 + 3 * i);
    let mut pdf = Pdf::new();
    pdf.catalog(catalog).pages(tree);
    let n = images.len() as i32;
    pdf.pages(tree).kids((0..n).map(page_ref)).count(n);
    for (i, im) in images.iter().enumerate() {
        let i = i as i32;
        let (page, image, contents) = (page_ref(i), Ref::new(4 + 3 * i), Ref::new(5 + 3 * i));
        let (w, h) = (
            im.width as f32 * 72.0 / 300.0,
            im.height as f32 * 72.0 / 300.0,
        );
        let mut p = pdf.page(page);
        p.media_box(Rect::new(0.0, 0.0, w, h))
            .parent(tree)
            .contents(contents);
        p.resources().x_objects().pair(Name(b"Im1"), image);
        p.finish();
        let mut x = pdf.image_xobject(image, im.data);
        x.width(im.width as i32)
            .height(im.height as i32)
            .bits_per_component(im.bits);
        if im.grey {
            x.color_space().device_gray();
        } else {
            x.color_space().device_rgb();
        }
        if let Some(f) = im.filter {
            x.filter(f);
        }
        if let Some(k) = im.ccitt_k {
            x.decode_parms()
                .k(k)
                .columns(im.width as i32)
                .rows(im.height as i32);
        }
        x.finish();
        let mut c = Content::new();
        c.save_state()
            .transform([w, 0.0, 0.0, h, 0.0, 0.0])
            .x_object(Name(b"Im1"))
            .restore_state();
        pdf.stream(contents, &c.finish());
    }
    pdf.finish()
}

/// A scanned PDF: each picture a JPEG page, as scanners write them.
pub fn scanned_pdf(pages: &[GrayImage]) -> Vec<u8> {
    let jpegs: Vec<Vec<u8>> = pages.iter().map(jpeg).collect();
    let images: Vec<TestImage> = pages
        .iter()
        .zip(&jpegs)
        .map(|(p, data)| TestImage {
            width: p.width(),
            height: p.height(),
            bits: 8,
            grey: true,
            filter: Some(pdf_writer::Filter::DctDecode),
            ccitt_k: None,
            data,
        })
        .collect();
    pdf_of_images(&images)
}
