//! Guards the iOS app icon set that `scripts/make-icons.py` writes: every file
//! the asset catalog lists is there at the listed pixel size, and none of them
//! carries transparency, since App Store Connect refuses an icon with an alpha
//! channel. The icon itself can only be seen on a Mac; its shape is checked here.

use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use flate2::read::ZlibDecoder;
use serde_json::Value;

const ICONSET: &str = "apps/desktop/src-tauri/gen/apple/Assets.xcassets/AppIcon.appiconset";
const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const RGB: u8 = 2;

/// One image the catalog lists: its file and the pixel size it must have.
struct Listed {
    filename: String,
    pixels: u32,
}

/// What a PNG says about itself: its IHDR fields and the kinds of its chunks.
struct Png {
    width: u32,
    height: u32,
    bit_depth: u8,
    colour_type: u8,
    chunks: Vec<String>,
}

fn iconset() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(ICONSET)
}

/// `"83.5x83.5"` at `"2x"` is 167 pixels: the point size times the scale, rounded.
fn pixels(size: &str, scale: &str) -> u32 {
    let (width, height) = size.split_once('x').expect("size is WxH");
    assert_eq!(width, height, "the catalog lists a square: {size}");
    let points: f64 = width.parse().expect("size is a number");
    let factor: f64 = scale.trim_end_matches('x').parse().expect("scale is Nx");
    (points * factor).round() as u32
}

fn listed() -> Vec<Listed> {
    let path = iconset().join("Contents.json");
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path:?}: {e}"));
    let catalog: Value = serde_json::from_str(&text).expect("Contents.json is JSON");
    let images = catalog["images"]
        .as_array()
        .expect("Contents.json has images");
    assert!(!images.is_empty(), "the catalog lists no image");
    images
        .iter()
        .map(|image| {
            let field = |name: &str| {
                image[name]
                    .as_str()
                    .unwrap_or_else(|| panic!("an image has no {name}: {image}"))
                    .to_owned()
            };
            Listed {
                filename: field("filename"),
                pixels: pixels(&field("size"), &field("scale")),
            }
        })
        .collect()
}

fn read_png(name: &str) -> Png {
    let path = iconset().join(name);
    let bytes = fs::read(&path).unwrap_or_else(|e| panic!("read {path:?}: {e}"));
    assert!(bytes.starts_with(SIGNATURE), "{name} is not a PNG");
    let mut chunks = Vec::new();
    let mut at = SIGNATURE.len();
    let mut header = None;
    while at + 8 <= bytes.len() {
        let length = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let kind = String::from_utf8_lossy(&bytes[at + 4..at + 8]).into_owned();
        let data = &bytes[at + 8..at + 8 + length];
        if kind == "IHDR" {
            header = Some(data.to_vec());
        }
        let end = kind == "IEND";
        chunks.push(kind);
        at += 12 + length;
        if end {
            break;
        }
    }
    let header = header.unwrap_or_else(|| panic!("{name} has no IHDR"));
    Png {
        width: u32::from_be_bytes(header[0..4].try_into().unwrap()),
        height: u32::from_be_bytes(header[4..8].try_into().unwrap()),
        bit_depth: header[8],
        colour_type: header[9],
        chunks,
    }
}

#[test]
fn the_folder_holds_exactly_the_pngs_the_catalog_lists() {
    let wanted: BTreeSet<String> = listed().into_iter().map(|l| l.filename).collect();
    let present: BTreeSet<String> = fs::read_dir(iconset())
        .expect("the iconset folder exists")
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".png"))
        .collect();
    let missing: Vec<_> = wanted.difference(&present).collect();
    let extra: Vec<_> = present.difference(&wanted).collect();
    assert!(missing.is_empty(), "listed but missing: {missing:?}");
    assert!(extra.is_empty(), "present but not listed: {extra:?}");
}

#[test]
fn every_listed_icon_has_its_listed_pixel_size() {
    let wrong: Vec<String> = listed()
        .iter()
        .filter_map(|l| {
            let png = read_png(&l.filename);
            (png.width != l.pixels || png.height != l.pixels).then(|| {
                format!(
                    "{} is {}x{}, the catalog wants {}",
                    l.filename, png.width, png.height, l.pixels
                )
            })
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn every_listed_icon_is_eight_bit_rgb_without_alpha() {
    let wrong: Vec<String> = listed()
        .iter()
        .filter_map(|l| {
            let png = read_png(&l.filename);
            (png.bit_depth != 8 || png.colour_type != RGB).then(|| {
                format!(
                    "{}: bit depth {}, colour type {} (want 8, {RGB})",
                    l.filename, png.bit_depth, png.colour_type
                )
            })
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn no_listed_icon_carries_a_transparency_chunk() {
    let wrong: Vec<String> = listed()
        .into_iter()
        .filter(|l| read_png(&l.filename).chunks.iter().any(|c| c == "tRNS"))
        .map(|l| l.filename)
        .collect();
    assert!(wrong.is_empty(), "tRNS in {wrong:?}");
}

#[test]
fn the_script_writes_the_ios_set_from_the_catalog() {
    // `just icons` runs this script; it must know the iOS set, and take its
    // sizes from Contents.json rather than a table of its own.
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/make-icons.py");
    let text = fs::read_to_string(&script).expect("read make-icons.py");
    assert!(
        text.contains("AppIcon.appiconset"),
        "make-icons.py does not name the iOS iconset"
    );
    assert!(
        text.contains("Contents.json"),
        "make-icons.py does not read the catalog"
    );
}

const WHITE: [u8; 3] = [0xFF, 0xFF, 0xFF];
const BRAND_DOT: [u8; 3] = [0x6F, 0x86, 0xD6];

/// The RGB pixels of an 8-bit RGB PNG, row by row, with the row filters undone.
fn rgb_pixels(name: &str, size: usize) -> Vec<Vec<[u8; 3]>> {
    let bytes = fs::read(iconset().join(name)).unwrap();
    let mut compressed = Vec::new();
    let mut at = SIGNATURE.len();
    while at + 8 <= bytes.len() {
        let length = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        if &bytes[at + 4..at + 8] == b"IDAT" {
            compressed.extend_from_slice(&bytes[at + 8..at + 8 + length]);
        }
        at += 12 + length;
    }
    let mut raw = Vec::new();
    ZlibDecoder::new(&compressed[..])
        .read_to_end(&mut raw)
        .unwrap_or_else(|e| panic!("inflate {name}: {e}"));
    let stride = size * 3;
    assert_eq!(
        raw.len(),
        size * (stride + 1),
        "{name}: wrong image data length"
    );
    let mut previous = vec![0u8; stride];
    let mut rows = Vec::with_capacity(size);
    for line in raw.chunks(stride + 1) {
        let row = unfilter(line[0], &line[1..], &previous);
        rows.push(row.chunks(3).map(|p| [p[0], p[1], p[2]]).collect());
        previous = row;
    }
    rows
}

/// Undoes one PNG row filter (RFC 2083, 6.2) with three bytes per pixel.
fn unfilter(filter: u8, line: &[u8], above: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; line.len()];
    for i in 0..line.len() {
        let a = if i >= 3 { out[i - 3] } else { 0 };
        let b = above[i];
        let c = if i >= 3 { above[i - 3] } else { 0 };
        let predicted = match filter {
            0 => 0,
            1 => a,
            2 => b,
            3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
            4 => paeth(a, b, c),
            other => panic!("unknown PNG filter {other}"),
        };
        out[i] = line[i].wrapping_add(predicted);
    }
    out
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = (
        (p - i16::from(a)).abs(),
        (p - i16::from(b)).abs(),
        (p - i16::from(c)).abs(),
    );
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

#[test]
fn every_listed_icon_is_the_brand_dot_on_a_full_white_square() {
    // iOS masks the icon itself, so the drawing fills the canvas: white to the
    // very corners (no inset tile of its own) and the brand dot in the middle,
    // 53% of the width across.
    let wrong: Vec<String> = listed()
        .iter()
        // A file that is not 8-bit RGB is reported by the colour type test.
        .filter(|l| read_png(&l.filename).colour_type == RGB)
        .filter_map(|l| {
            let size = l.pixels as usize;
            let rows = rgb_pixels(&l.filename, size);
            let centre = size / 2;
            let outside_dot = centre + (size as f64 * 0.35) as usize;
            let checks = [
                ("top-left corner", rows[0][0], WHITE),
                ("bottom-right corner", rows[size - 1][size - 1], WHITE),
                ("centre", rows[centre][centre], BRAND_DOT),
                ("beside the dot", rows[centre][outside_dot], WHITE),
            ];
            let bad: Vec<String> = checks
                .iter()
                .filter(|(_, got, want)| got != want)
                .map(|(place, got, want)| format!("{place} is {got:02x?}, want {want:02x?}"))
                .collect();
            (!bad.is_empty()).then(|| format!("{}: {}", l.filename, bad.join("; ")))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}
