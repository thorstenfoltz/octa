//! Unit tests for picture decoding. Included via `#[path]`. No models.

use std::io::Write as _;

use super::*;
use crate::formats::ocr::testing::{TestImage, g4, pdf_of_images, png, scanned_pdf, tiff_pages};

/// A black bar on white, 64 x 32.
fn page() -> GrayImage {
    GrayImage::from_fn(64, 32, |x, y| {
        Luma([if (8..56).contains(&x) && (12..20).contains(&y) {
            0
        } else {
            255
        }])
    })
}

/// `assert_eq!` would print every pixel of both.
fn same(got: &GrayImage) {
    assert!(*got == page(), "not the picture that went in");
}

fn image_of_first_page(pdf: &[u8]) -> Option<PageImage> {
    let doc = Document::load_mem(pdf).unwrap();
    let id = *doc.get_pages().values().next().unwrap();
    pdf_page_image(&doc, id)
}

fn ready(p: Option<PageImage>) -> GrayImage {
    match p {
        Some(PageImage::Ready(g)) => g,
        other => panic!("expected a picture, got {other:?}"),
    }
}

fn zlib(bytes: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(bytes).unwrap();
    z.finish().unwrap()
}

fn grey(data: &[u8], filter: Option<pdf_writer::Filter>) -> Vec<u8> {
    pdf_of_images(&[TestImage {
        width: 64,
        height: 32,
        bits: 8,
        grey: true,
        filter,
        ccitt_k: None,
        data,
    }])
}

#[test]
fn a_jpeg_page_decodes_close_to_the_original() {
    let g = ready(image_of_first_page(&scanned_pdf(&[page()])));
    assert_eq!(g.dimensions(), (64, 32));
    assert!(g.get_pixel(32, 16).0[0] < 64);
    assert!(g.get_pixel(2, 2).0[0] > 192);
}

#[test]
fn a_flate_grey_page_decodes_exactly() {
    let data = zlib(page().as_raw());
    let g = ready(image_of_first_page(&grey(
        &data,
        Some(pdf_writer::Filter::FlateDecode),
    )));
    same(&g);
}

#[test]
fn an_uncompressed_one_bit_page_decodes_exactly() {
    let p = page();
    let mut data = Vec::new();
    for y in 0..32 {
        for byte in 0..8 {
            let mut b = 0u8;
            for bit in 0..8 {
                if p.get_pixel(byte * 8 + bit, y).0[0] > 127 {
                    b |= 0x80 >> bit;
                }
            }
            data.push(b);
        }
    }
    let pdf = pdf_of_images(&[TestImage {
        width: 64,
        height: 32,
        bits: 1,
        grey: true,
        filter: None,
        ccitt_k: None,
        data: &data,
    }]);
    same(&ready(image_of_first_page(&pdf)));
}

#[test]
fn a_ccitt_group_4_page_decodes_exactly() {
    let data = g4(&page());
    let pdf = pdf_of_images(&[TestImage {
        width: 64,
        height: 32,
        bits: 1,
        grey: true,
        filter: Some(pdf_writer::Filter::CcittFaxDecode),
        ccitt_k: Some(-1),
        data: &data,
    }]);
    same(&ready(image_of_first_page(&pdf)));
}

#[test]
fn an_rgb_page_becomes_grey() {
    let data: Vec<u8> = (0..64 * 32).flat_map(|_| [255u8, 0, 0]).collect();
    let pdf = pdf_of_images(&[TestImage {
        width: 64,
        height: 32,
        bits: 8,
        grey: false,
        filter: None,
        ccitt_k: None,
        data: &data,
    }]);
    // Mostly dark, so it is also turned round: 255 - 76.
    assert_eq!(ready(image_of_first_page(&pdf)).get_pixel(0, 0).0[0], 179);
}

#[test]
fn jbig2_and_jpeg_2000_are_named_never_guessed() {
    for (filter, kind) in [
        (pdf_writer::Filter::Jbig2Decode, "JBIG2"),
        (pdf_writer::Filter::JpxDecode, "JPEG 2000"),
    ] {
        match image_of_first_page(&grey(b"not decoded", Some(filter))) {
            Some(PageImage::Unreadable(k)) => assert_eq!(k, kind),
            other => panic!("expected {kind}, got {other:?}"),
        }
    }
}

#[test]
fn a_dark_page_is_turned_to_dark_print_on_white() {
    let mut dark = page();
    image::imageops::invert(&mut dark);
    let data = zlib(dark.as_raw());
    let g = ready(image_of_first_page(&grey(
        &data,
        Some(pdf_writer::Filter::FlateDecode),
    )));
    same(&g);
}

#[test]
fn an_oversized_picture_is_refused_by_its_stated_size() {
    let pdf = pdf_of_images(&[TestImage {
        width: 20_000,
        height: 1,
        bits: 8,
        grey: true,
        filter: None,
        ccitt_k: None,
        data: b"tiny",
    }]);
    match image_of_first_page(&pdf) {
        Some(PageImage::Unreadable(k)) => assert_eq!(k, t("ocr.too_large")),
        other => panic!("expected too large, got {other:?}"),
    }
}

#[test]
fn every_page_of_a_tiff_is_counted_and_read() {
    let mut dark = page();
    image::imageops::invert(&mut dark);
    let f = tempfile::Builder::new().suffix(".tiff").tempfile().unwrap();
    std::fs::write(f.path(), tiff_pages(&[page(), dark])).unwrap();
    assert_eq!(picture_page_count(f.path()).unwrap(), 2);
    same(&picture_page(f.path(), 0).unwrap());
    same(&picture_page(f.path(), 1).unwrap());
}

#[test]
fn a_png_has_one_page_and_reads_back() {
    let f = tempfile::Builder::new().suffix(".png").tempfile().unwrap();
    std::fs::write(f.path(), png(&page())).unwrap();
    assert_eq!(picture_page_count(f.path()).unwrap(), 1);
    same(&picture_page(f.path(), 0).unwrap());
}

#[test]
fn a_transparent_png_lies_on_white_paper() {
    let rgba = image::RgbaImage::from_fn(64, 32, |x, y| {
        if (8..56).contains(&x) && (12..20).contains(&y) {
            image::Rgba([0, 0, 0, 255])
        } else {
            image::Rgba([0, 0, 0, 0])
        }
    });
    let f = tempfile::Builder::new().suffix(".png").tempfile().unwrap();
    rgba.save_with_format(f.path(), image::ImageFormat::Png)
        .unwrap();
    same(&picture_page(f.path(), 0).unwrap());
}

/// White, 64 x 32, with a black square in the top left corner.
fn corner() -> GrayImage {
    GrayImage::from_fn(64, 32, |x, y| Luma([if x < 8 && y < 8 { 0 } else { 255 }]))
}

/// [`corner`] after a quarter turn clockwise.
fn is_corner_turned(g: &GrayImage) {
    assert_eq!(g.dimensions(), (32, 64));
    assert!(g.get_pixel(28, 4).0[0] < 64);
    assert!(g.get_pixel(4, 4).0[0] > 192);
}

#[test]
fn a_page_marked_as_turned_is_read_upright() {
    let mut doc = Document::load_mem(&scanned_pdf(&[corner()])).unwrap();
    let id = *doc.get_pages().values().next().unwrap();
    doc.get_dictionary_mut(id).unwrap().set("Rotate", 90);
    is_corner_turned(&ready(pdf_page_image(&doc, id)));
}

#[test]
fn a_page_turned_by_its_parent_is_read_upright() {
    let mut doc = Document::load_mem(&scanned_pdf(&[corner()])).unwrap();
    let id = *doc.get_pages().values().next().unwrap();
    let parent = doc.get_dictionary(id).unwrap().get(b"Parent");
    let parent = parent.and_then(Object::as_reference).unwrap();
    doc.get_dictionary_mut(parent).unwrap().set("Rotate", -270);
    is_corner_turned(&ready(pdf_page_image(&doc, id)));
}

#[test]
fn a_phone_photo_lying_on_its_side_is_read_upright() {
    let jpeg = crate::formats::ocr::testing::jpeg(&corner());
    // An Exif block holding one tag: orientation 6, "turn right".
    let mut exif =
        b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec();
    let mut app1 = vec![0xFF, 0xE1];
    app1.extend(((exif.len() + 2) as u16).to_be_bytes());
    app1.append(&mut exif);
    let mut photo = jpeg[..2].to_vec();
    photo.extend(app1);
    photo.extend(&jpeg[2..]);
    let f = tempfile::Builder::new().suffix(".jpg").tempfile().unwrap();
    std::fs::write(f.path(), photo).unwrap();
    is_corner_turned(&picture_page(f.path(), 0).unwrap());
}

#[test]
fn fax_settings_in_a_list_are_found() {
    let data = g4(&page());
    let mut doc = Document::load_mem(&pdf_of_images(&[TestImage {
        width: 64,
        height: 32,
        bits: 1,
        grey: true,
        filter: Some(pdf_writer::Filter::CcittFaxDecode),
        ccitt_k: Some(-1),
        data: &data,
    }]))
    .unwrap();
    let id = *doc.get_pages().values().next().unwrap();
    let image = doc.get_page_images(id).unwrap()[0].id;
    let dict = &mut doc
        .get_object_mut(image)
        .unwrap()
        .as_stream_mut()
        .unwrap()
        .dict;
    let parms = dict.get(b"DecodeParms").unwrap().clone();
    dict.set("DecodeParms", Object::Array(vec![parms]));
    same(&ready(pdf_page_image(&doc, id)));
}

#[test]
fn a_picture_whose_pixels_need_too_much_room_is_refused() {
    // 16,000 x 16,000 of colour, 768 MB unpacked, in a few hundred bytes.
    let mut head = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    head.extend([0, 0, 0x3e, 0x80, 0, 0, 0x3e, 0x80, 8, 2, 0, 0, 0]);
    let mut crc = flate2::Crc::new();
    crc.update(&head[12..]);
    head.extend(crc.sum().to_be_bytes());
    head.extend(b"\0\0\0\0IDAT\x35\xaf\x06\x1e");
    let err = crate::data::binary_kind::decode_image(&head).unwrap_err();
    assert!(
        format!("{err:#}").to_lowercase().contains("memory limit"),
        "{err:#}"
    );
}

/// A TIFF as a fax or an office scanner writes it: one bit a pixel, Group 4.
#[test]
fn a_fax_compressed_tiff_is_read() {
    let data = g4(&page());
    let mut tiff = b"II*\0\x08\0\0\0\x09\0".to_vec();
    // Width, height, bits, compression 4, white is 0, where the data is,
    // samples, rows, how long the data is.
    let entries = [
        (256u16, 64u32),
        (257, 32),
        (258, 1),
        (259, 4),
        (262, 0),
        (273, 8 + 2 + 9 * 12 + 4),
        (277, 1),
        (278, 32),
        (279, data.len() as u32),
    ];
    for (tag, value) in entries {
        tiff.extend(tag.to_le_bytes());
        tiff.extend(4u16.to_le_bytes());
        tiff.extend(1u32.to_le_bytes());
        tiff.extend(value.to_le_bytes());
    }
    tiff.extend([0; 4]);
    tiff.extend(data);
    let f = tempfile::Builder::new().suffix(".tif").tempfile().unwrap();
    std::fs::write(f.path(), tiff).unwrap();
    same(&picture_page(f.path(), 0).unwrap());
}
