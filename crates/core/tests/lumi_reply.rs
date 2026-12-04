//! Contract for `hulahoop_core::read_lumi_answer`: Lumi's `{reply, proposal}`
//! comes out of every shape a model writes it in, and a text with no answer
//! object falls back to itself, never to raw JSON. The texts are the runner's
//! fixtures, so both crates test the same words.
use hulahoop_core::{read_lumi_answer, LumiAnswer, LumiFormat};
use serde_json::{json, Value};

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../runner/src/exec/tests/fixtures/lumi/",
            $name
        ))
    };
}

fn canonical() -> Value {
    serde_json::from_str(fixture!("canonical.json")).unwrap()
}

/// The shapes that hold a complete answer object, by fixture name.
const OBJECT_SHAPES: [(&str, &str); 9] = [
    ("plain", fixture!("shapes/plain.txt")),
    ("fenced-json", fixture!("shapes/fenced-json.txt")),
    ("fenced-plain", fixture!("shapes/fenced-plain.txt")),
    ("prose-around", fixture!("shapes/prose-around.txt")),
    ("double-encoded", fixture!("shapes/double-encoded.txt")),
    ("string-literal", fixture!("shapes/string-literal.txt")),
    ("several", fixture!("shapes/several.txt")),
    (
        "complete-then-truncated",
        fixture!("shapes/complete-then-truncated.txt"),
    ),
    ("raw-newlines", fixture!("shapes/raw-newlines.txt")),
];

fn assert_fallback(name: &str, answer: &LumiAnswer) {
    assert!(
        matches!(answer.format, LumiFormat::Text),
        "{name}: a text with no answer object is read as text"
    );
    assert!(
        answer.proposal.is_none(),
        "{name}: a fallback has no proposal"
    );
    assert!(
        !answer.reply.trim_start().starts_with("{\"reply\""),
        "{name}: a fallback never shows the raw object: {}",
        answer.reply
    );
}

#[test]
fn every_shape_gives_the_canonical_answer() {
    let canonical = canonical();
    for (name, text) in OBJECT_SHAPES {
        let answer = read_lumi_answer(text);
        assert!(
            matches!(answer.format, LumiFormat::Object),
            "{name}: read as an object"
        );
        assert_eq!(answer.reply, canonical["reply"], "{name}: reply");
        assert_eq!(
            answer.proposal.as_ref(),
            Some(&canonical["proposal"]),
            "{name}: proposal"
        );
    }
}

#[test]
fn a_truncated_object_falls_back_to_its_reply_so_far() {
    let answer = read_lumi_answer(fixture!("shapes/truncated.txt"));
    assert_fallback("truncated", &answer);
    assert_eq!(
        answer.reply,
        "**Two tasks are ready.** HUL-3 waits on a review.\n\n- Plan HUL-4 first\n- The"
    );
}

#[test]
fn prose_with_no_object_falls_back_to_the_prose() {
    let text = fixture!("shapes/no-object.txt");
    let answer = read_lumi_answer(text);
    assert_fallback("no-object", &answer);
    assert_eq!(answer.reply, text.trim());
}

/// An answer in the shape a Lumi on Pi + deepseek flash gives: real line
/// breaks inside `reply`, which strict JSON refuses.
#[test]
fn the_pi_deepseek_example_is_read_as_an_object() {
    let answer = read_lumi_answer(fixture!("pi-deepseek-example.txt"));
    assert!(matches!(answer.format, LumiFormat::Object));
    assert!(
        answer
            .reply
            .starts_with("**Two tasks are waiting on a person, and nothing else can move.**"),
        "{}",
        answer.reply
    );
    assert!(answer
        .reply
        .contains("titles.\n\n**Suggested order**\n\n1. "));
    assert!(answer
        .reply
        .contains("\"Write down what the import must keep."));
    assert!(answer.reply.ends_with("Nothing moves until you tick."));
    assert!(!answer.reply.contains("\"proposal\":"));
    let proposal = answer.proposal.expect("a proposal");
    assert_eq!(proposal["title"], "Example: start the import work");
    let items = proposal["items"].as_array().expect("items");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["action"], "comment");
    assert_eq!(items[1]["args"], json!({"issue": "EX-4"}));
    assert!(items[0]["args"]["body"]
        .as_str()
        .unwrap()
        .contains("(`tests/parse.rs`).\n\nIf that is all"));
}

/// Valid JSON that is not an answer is shown as code, not as a reply.
#[test]
fn json_without_a_reply_is_shown_as_a_code_block() {
    let text = "{\"answer\": \"yes\", \"items\": [1, 2]}";
    let answer = read_lumi_answer(text);
    assert_fallback("json-without-reply", &answer);
    assert!(answer.reply.starts_with("```json"), "{}", answer.reply);
    assert!(answer.reply.contains(text));
}

/// A reply that only mentions JSON, or holds braces, is kept as written.
#[test]
fn a_reply_that_mentions_json_is_not_unwrapped() {
    let reply = "Send `{\"reply\": \"x\"}` to test it, and use {x} in templates.";
    let text = json!({ "reply": reply, "proposal": null }).to_string();
    let answer = read_lumi_answer(&text);
    assert!(matches!(answer.format, LumiFormat::Object));
    assert_eq!(answer.reply, reply);
    assert!(answer.proposal.is_none(), "a null proposal is no proposal");
}

/// A proposal that is not an object is dropped; the reply stays.
#[test]
fn a_proposal_that_is_not_an_object_is_dropped() {
    let text = json!({ "reply": "Done.", "proposal": "plan HUL-4" }).to_string();
    let answer = read_lumi_answer(&text);
    assert!(matches!(answer.format, LumiFormat::Object));
    assert_eq!(answer.reply, "Done.");
    assert!(answer.proposal.is_none());
}
