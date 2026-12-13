use crate::lumi::task_files::COPY_LIMIT_BYTES;
use crate::mcp::artifact_tools::read::Content;
use crate::mcp::artifact_tools::zip::{entry_text, is_zip, listing};
use ::zip::write::SimpleFileOptions;
use ::zip::{CompressionMethod, ZipWriter};
use serde_json::json;
use std::io::{Cursor, Write};

/// A deflated archive of `files`, with one directory before them.
fn archive(files: &[(&str, &[u8])]) -> Cursor<Vec<u8>> {
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    writer.add_directory("docs/", options).unwrap();
    for (name, bytes) in files {
        writer.start_file(*name, options).unwrap();
        writer.write_all(bytes).unwrap();
    }
    let mut written = writer.finish().unwrap();
    written.set_position(0);
    written
}

fn unread(content: Content) -> String {
    match content {
        Content::Unread(reason) => reason,
        Content::Text(text) => panic!("read {} bytes", text.len()),
    }
}

#[test]
fn a_listing_skips_directories_and_gives_uncompressed_sizes() {
    let listed = listing(archive(&[("docs/a.md", &[b'a'; 300]), ("b.txt", b"bee")]));
    assert_eq!(
        listed,
        json!({ "entries": [{"path": "docs/a.md", "size": 300}, {"path": "b.txt", "size": 3}],
                "entries_left_out": 0 })
    );
}

#[test]
fn a_listing_of_501_files_counts_the_last() {
    let names: Vec<String> = (0..501).map(|n| format!("{n}.txt")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
    let listed = listing(archive(&files));
    assert_eq!(listed["entries"].as_array().unwrap().len(), 500);
    assert_eq!(listed["entries_left_out"], 1);
}

#[test]
fn one_entry_is_read_as_text() {
    let read = entry_text(archive(&[("docs/a.md", b"# A\n")]), "p.zip", "docs/a.md");
    match read.unwrap() {
        Content::Text(text) => assert_eq!(text, "# A\n"),
        Content::Unread(reason) => panic!("{reason}"),
    }
}

#[test]
fn a_large_a_binary_and_a_missing_entry_answer_as_the_contract_says() {
    let big = vec![b'a'; COPY_LIMIT_BYTES as usize + 1];
    let files: [(&str, &[u8]); 2] = [("big.txt", &big), ("img/shot.png", b"\x89PNG")];
    let reason = unread(entry_text(archive(&files), "p.zip", "big.txt").unwrap());
    assert_eq!(reason, "over the 10 MB limit (10485761 bytes)");
    let reason = unread(entry_text(archive(&files), "p.zip", "img/shot.png").unwrap());
    assert_eq!(reason, "not text (shot.png)");
    let missing = entry_text(archive(&files), "p.zip", "nope.md").unwrap_err();
    assert_eq!(missing.to_string(), "no such entry in p.zip: nope.md");
}

#[test]
fn bytes_that_are_not_a_zip_could_not_be_read() {
    let bytes = Cursor::new(b"not a zip".to_vec());
    assert_eq!(listing(bytes), json!({ "unread": "could not be read" }));
    assert!(is_zip("application/octet-stream", "Many.ZIP"));
    assert!(!is_zip("text/plain", "notes.txt"));
}
