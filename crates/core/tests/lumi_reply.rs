//! Contract for `hulahoop_core::read_lumi_answer`: Lumi's `{reply, chips,
//! skipped}` comes out of every shape a model writes it in, and a text with no answer
//! object falls back to itself, never to raw JSON. The texts are the runner's
//! fixtures, so both crates test the same words.
use hulahoop_core::{
    lumi_chips, lumi_skipped, read_lumi_answer, LumiAnswer, LumiFormat, LumiSkipped,
};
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
    assert!(answer.chips.is_empty(), "{name}: a fallback has no chips");
    assert!(
        answer.skipped.is_empty(),
        "{name}: a fallback skips nothing"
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
        assert!(answer.chips.is_empty(), "{name}: chips");
        assert!(answer.skipped.is_empty(), "{name}: skipped");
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
}

/// An old answer with a proposal still gives its reply; the proposal is not
/// read, whatever its shape.
#[test]
fn an_old_answer_with_a_proposal_still_gives_its_reply() {
    for proposal in [
        json!({"title": "Plan EX-4", "items": []}),
        json!("plan EX-4"),
    ] {
        let text = json!({ "reply": "Done.", "proposal": proposal }).to_string();
        let answer = read_lumi_answer(&text);
        assert!(matches!(answer.format, LumiFormat::Object), "{text}");
        assert_eq!(answer.reply, "Done.");
        assert!(answer.chips.is_empty() && answer.skipped.is_empty());
    }
    // An answer that is only a proposal is still an answer object.
    let only = json!({ "proposal": {"title": "Plan EX-4", "items": []} }).to_string();
    let answer = read_lumi_answer(&only);
    assert!(matches!(answer.format, LumiFormat::Object), "{only}");
    assert_eq!(answer.reply, "");
}

fn skipped(task: Option<&str>, reason: &str) -> LumiSkipped {
    LumiSkipped {
        task: task.map(str::to_string),
        reason: reason.to_string(),
    }
}

#[test]
fn chips_and_skipped_are_read_from_the_answer() {
    let text = json!({
        "reply": "Moved EX-3 to todo.",
        "chips": ["Start EX-3", "Plan EX-4"],
        "skipped": [
            {"task": "EX-5", "reason": "It is waiting on a person."},
            {"reason": "There was nothing else to move."}
        ]
    })
    .to_string();
    let answer = read_lumi_answer(&format!("Here it is:\n```json\n{text}\n```"));
    assert!(matches!(answer.format, LumiFormat::Object));
    assert_eq!(answer.reply, "Moved EX-3 to todo.");
    assert_eq!(answer.chips, ["Start EX-3", "Plan EX-4"]);
    assert_eq!(
        answer.skipped,
        [
            skipped(Some("EX-5"), "It is waiting on a person."),
            skipped(None, "There was nothing else to move.")
        ]
    );
}

#[test]
fn chips_are_trimmed_and_capped_and_bad_ones_dropped() {
    let long = "x".repeat(61);
    let sixty = "y".repeat(60);
    let value = json!({"chips": [
        "  Start EX-3  ", "", "   ", long, 7, null, {"text": "EX-4"}, sixty,
        "Plan EX-4", "Cancel EX-5", "Fifth one"
    ]});
    assert_eq!(
        lumi_chips(&value),
        [
            "Start EX-3".to_string(),
            sixty,
            "Plan EX-4".into(),
            "Cancel EX-5".into()
        ],
        "empty, over 60 characters and non-strings are dropped; the first 4 kept"
    );
    assert!(lumi_chips(&json!({"chips": "Start EX-3"})).is_empty());
    assert!(lumi_chips(&json!({"reply": "no chips"})).is_empty());
}

#[test]
fn skipped_entries_are_capped_and_malformed_ones_dropped() {
    let value = json!({"skipped": [
        {"task": "EX-3", "reason": "r".repeat(250)},
        {"task": "EX-4", "reason": ""},
        {"task": "EX-4"},
        {"task": "EX-4", "reason": 5},
        "EX-4: a bare string",
        {"task": "", "reason": "An empty task is no task."},
        {"task": "t".repeat(41), "reason": "A long task is no task."},
        {"task": 9, "reason": "A number is no task."},
        {"task": "EX-6", "reason": "Kept."}
    ]});
    let read = lumi_skipped(&value);
    assert_eq!(
        read,
        [
            skipped(Some("EX-3"), &"r".repeat(200)),
            skipped(None, "An empty task is no task."),
            skipped(None, "A long task is no task."),
            skipped(None, "A number is no task."),
            skipped(Some("EX-6"), "Kept."),
        ]
    );

    let many: Vec<Value> = (0..25)
        .map(|n| json!({"task": format!("EX-{n}"), "reason": "Not asked."}))
        .collect();
    let read = lumi_skipped(&json!({ "skipped": many }));
    assert_eq!(read.len(), 20, "the first 20 are kept");
    assert_eq!(read[19].task.as_deref(), Some("EX-19"));
    assert!(lumi_skipped(&json!({"skipped": {"reason": "x"}})).is_empty());
}

#[test]
fn a_skipped_entry_round_trips_through_serde() {
    let entry = skipped(Some("EX-3"), "Not asked.");
    let text = serde_json::to_string(&entry).unwrap();
    assert_eq!(serde_json::from_str::<LumiSkipped>(&text).unwrap(), entry);
    let bare: LumiSkipped = serde_json::from_value(json!({"reason": "Not asked."})).unwrap();
    assert_eq!(bare, skipped(None, "Not asked."));
}

/// A reply that holds another answer object: its lists win when not empty.
#[test]
fn the_inner_answer_lists_win_when_not_empty() {
    let inner = json!({
        "reply": "Inner words.",
        "chips": ["Inner chip"],
        "skipped": [{"task": "EX-7", "reason": "Inner reason."}]
    })
    .to_string();
    let outer = json!({
        "reply": inner,
        "chips": ["Outer chip"],
        "skipped": [{"reason": "Outer reason."}]
    })
    .to_string();
    let answer = read_lumi_answer(&outer);
    assert_eq!(answer.reply, "Inner words.");
    assert_eq!(answer.chips, ["Inner chip"]);
    assert_eq!(answer.skipped, [skipped(Some("EX-7"), "Inner reason.")]);

    let inner = json!({"reply": "Inner words."}).to_string();
    let outer = json!({
        "reply": inner,
        "chips": ["Outer chip"],
        "skipped": [{"reason": "Outer reason."}]
    })
    .to_string();
    let answer = read_lumi_answer(&outer);
    assert_eq!(answer.reply, "Inner words.");
    assert_eq!(
        answer.chips,
        ["Outer chip"],
        "an empty inner list keeps the outer one"
    );
    assert_eq!(answer.skipped, [skipped(None, "Outer reason.")]);
}
