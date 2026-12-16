//! The macOS bundle's `pkg/macos/Info.plist` names the file types Finder's
//! Open With offers Octa for. Nothing else notices when it drifts: a type Octa
//! cannot read opens a window that says so, and a type left out is simply not
//! offered.

use std::collections::BTreeSet;
use std::path::Path;

fn read(rel: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)).unwrap()
}

/// The `<string>`s of the plist's `CFBundleTypeExtensions` arrays.
fn plist_extensions() -> BTreeSet<String> {
    let text = read("pkg/macos/Info.plist");
    text.split("<key>CFBundleTypeExtensions</key>")
        .skip(1)
        .flat_map(|rest| {
            let array = rest.split("</array>").next().unwrap();
            array
                .split("<string>")
                .skip(1)
                .map(|s| s.split("</string>").next().unwrap().to_string())
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn every_offered_file_type_is_one_octa_reads() {
    let readable: BTreeSet<String> = octa::formats::FormatRegistry::new()
        .all_extensions()
        .into_iter()
        .collect();
    let offered = plist_extensions();
    assert!(offered.len() > 40, "{offered:?}");
    let unreadable: Vec<_> = offered.difference(&readable).collect();
    assert!(unreadable.is_empty(), "no reader for {unreadable:?}");
}

#[test]
fn macos_offers_every_type_the_windows_store_copy_does() {
    let windows: BTreeSet<String> = read("windows/AppxManifest.xml")
        .split("<uap:FileType>.")
        .skip(1)
        .map(|s| s.split('<').next().unwrap().to_string())
        .collect();
    assert!(!windows.is_empty());
    let offered = plist_extensions();
    let missing: Vec<_> = windows.difference(&offered).collect();
    assert!(
        missing.is_empty(),
        "add to pkg/macos/Info.plist: {missing:?}"
    );
}

#[test]
fn the_release_bundle_is_built_from_this_plist() {
    let plist = read("pkg/macos/Info.plist");
    assert!(plist.contains("<string>@VERSION@</string>"));
    assert!(plist.contains("<key>LSHandlerRank</key><string>Alternate</string>"));
    let release = read(".github/workflows/release.yml");
    assert!(release.contains("pkg/macos/Info.plist"));
}

/// A picture opens through text recognition, which asks to download models
/// first; offering Octa as the program for every photo would be wrong.
#[test]
fn pictures_are_never_offered_as_file_types() {
    let offered = plist_extensions();
    let windows = read("windows/AppxManifest.xml").to_ascii_lowercase();
    for ext in octa::formats::image_reader::EXTENSIONS {
        assert!(
            !offered.contains(*ext),
            "pkg/macos/Info.plist offers .{ext}"
        );
        assert!(
            !windows.contains(&format!("<uap:filetype>.{ext}<")),
            "windows/AppxManifest.xml offers .{ext}"
        );
    }
    assert!(
        !read("pkg/linux/octa.desktop").contains("image/"),
        "pkg/linux/octa.desktop offers pictures"
    );
}
