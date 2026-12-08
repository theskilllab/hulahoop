use super::*;
use std::env;

fn scratch() -> PathBuf {
    let dir = env::temp_dir().join(format!("hulahoop-archive-file-{}", Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn event(seq: i64, payload: &str) -> StoredEvent {
    StoredEvent {
        id: Uuid::now_v7(),
        seq,
        kind: "stdout".into(),
        payload: payload.into(),
        created_at: "2026-12-08T10:00:00.123456789+00:00".into(),
    }
}

#[test]
fn events_read_back_exactly_as_written() {
    let dir = scratch();
    let events = vec![
        event(1, r#"{"text":"say \"hi\""}"#),
        event(2, "two\nlines, ünïcödé, 日本語 🎈"),
        event(3, ""),
    ];
    let mut writer = Writer::create(&dir).unwrap();
    writer.write(&events[..2]).unwrap();
    writer.write(&events[2..]).unwrap();
    writer.finish().unwrap();

    assert_eq!(read(&dir).unwrap(), events);
    assert!(!dir.join(format!("{FILE}.tmp")).exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_missing_archive_is_no_events() {
    let dir = scratch();
    assert_eq!(read(&dir).unwrap(), Vec::new());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_log_reads_the_same_plain_and_compressed() {
    let dir = scratch();
    let text = "{\"a\":1}\n{\"b\":\"ü\"}\n";
    fs::write(dir.join(LOG), text).unwrap();
    assert_eq!(read_log(&dir).unwrap(), text);

    compress_log(&dir).unwrap();

    assert!(!dir.join(LOG).exists());
    assert!(dir.join(LOG_GZ).exists());
    assert_eq!(read_log(&dir).unwrap(), text);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn no_log_reads_empty_and_compresses_to_nothing() {
    let dir = scratch();
    compress_log(&dir).unwrap();
    assert!(!dir.join(LOG_GZ).exists());
    assert_eq!(read_log(&dir).unwrap(), "");
    fs::remove_dir_all(dir).unwrap();
}
