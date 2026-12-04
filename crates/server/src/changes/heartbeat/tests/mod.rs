use super::add;
use crate::changes::WorkspaceChange;
use futures::{stream, StreamExt};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time;
use tokio_stream::wrappers::UnboundedReceiverStream;

const SHORT: Duration = Duration::from_millis(30);

fn named(table: &str) -> WorkspaceChange {
    WorkspaceChange {
        tables: vec![table.to_string()],
        ..WorkspaceChange::default()
    }
}

#[tokio::test]
async fn a_quiet_connection_hears_an_empty_change() {
    let mut heard = Box::pin(add(stream::pending(), SHORT));
    let beat = heard.next().await.expect("the stream is still open");
    assert_eq!(beat, WorkspaceChange::default());
    assert!(beat.tables.is_empty() && !beat.reload_all);
    // And again after the next quiet stretch.
    assert_eq!(heard.next().await, Some(WorkspaceChange::default()));
}

#[tokio::test]
async fn a_change_passes_through_and_none_is_lost_to_a_beat() {
    let (send, receive) = mpsc::unbounded_channel();
    let mut heard = Box::pin(add(UnboundedReceiverStream::new(receive), SHORT));
    send.send(named("issues")).unwrap();
    assert_eq!(heard.next().await, Some(named("issues")));

    // A beat comes while nothing is sent; the change sent after it still arrives.
    assert_eq!(heard.next().await, Some(WorkspaceChange::default()));
    send.send(named("runs")).unwrap();
    assert_eq!(heard.next().await, Some(named("runs")));
}

#[tokio::test]
async fn it_ends_when_the_changes_end() {
    let mut heard = Box::pin(add(stream::iter([named("issues")]), SHORT));
    assert_eq!(heard.next().await, Some(named("issues")));
    let end = time::timeout(Duration::from_secs(5), heard.next()).await;
    assert_eq!(end.expect("it ends at once"), None);
}
