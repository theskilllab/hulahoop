use crate::mcp::artifact_tools::read::{window, PIECE_BYTES};
use serde_json::{json, Value};

/// About 200 KiB of invented text, with two- and three-byte characters.
fn long_text() -> String {
    "Grüße aus Köln — ".repeat(10_000)
}

#[test]
fn following_next_offset_rebuilds_a_long_text_exactly() {
    let text = long_text();
    let (mut rebuilt, mut offset) = (String::new(), 0);
    loop {
        let piece = window(&text, offset).unwrap();
        let part = piece["text"].as_str().unwrap();
        assert!(part.len() <= PIECE_BYTES, "a piece of {}", part.len());
        rebuilt.push_str(part);
        assert_eq!(piece["remaining"], text.len() - rebuilt.len());
        match piece["next_offset"].as_u64() {
            Some(next) => offset = next as usize,
            None => break,
        }
    }
    assert_eq!(rebuilt, text);
}

#[test]
fn an_offset_inside_a_character_or_past_the_end_is_refused() {
    let text = "café";
    let inside = window(text, 4).unwrap_err().to_string();
    assert_eq!(inside, "offset 4 is inside a character");
    let past = window(text, 6).unwrap_err().to_string();
    assert_eq!(past, "offset 6 is past the end (5 bytes)");
}

#[test]
fn an_empty_text_at_zero_is_the_empty_piece() {
    let piece = window("", 0).unwrap();
    assert_eq!(
        (&piece["text"], &piece["next_offset"], &piece["remaining"]),
        (&json!(""), &Value::Null, &json!(0))
    );
}
