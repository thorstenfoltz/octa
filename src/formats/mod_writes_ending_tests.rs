use super::*;
use std::path::Path;

fn writes(path: &str) -> bool {
    let reg = FormatRegistry::new();
    let reader = reg.reader_for_path(Path::new(path)).unwrap();
    writes_ending(reader, Path::new(path))
}

#[test]
fn only_an_ending_a_reader_reads_but_does_not_write_is_refused() {
    assert!(!writes("a.xls"));
    assert!(!writes("a.XLSM"));
    assert!(writes("a.xlsx"));
    assert!(writes("a.csv"));
    // Matched by the Text fallback or by file name, not by an ending.
    assert!(writes("notes.weird"));
    assert!(writes("Dockerfile"));
    // An e-invoice lists no endings at all.
    assert!(writes_ending(
        &einvoice::EInvoiceReader,
        Path::new("invoice.xml")
    ));
}
