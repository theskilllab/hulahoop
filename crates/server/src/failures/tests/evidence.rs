//! What the `failure` request shows of a run is redacted before it is cut.

use super::*;
use crate::failures::evidence::evidence;
use hulahoop_core::redact::Redactor;

/// A secret of 30 characters the redactor has learned.
const SECRET: &str = "sk-or-v1-cut-order-4f1c9a7e2b6";

#[tokio::test]
async fn a_secret_that_straddles_the_cut_is_redacted_whole() {
    let stage = ready("evidence-cut").await;
    let mut run = RunService::new(&stage.engine.db)
        .get(stage.run)
        .await
        .unwrap();
    run.error = Some("the setup failed".to_string());
    fs::create_dir_all(&run.artifact_dir).unwrap();
    let filler = "x".repeat(390);
    fs::write(
        format!("{}/setup.log", run.artifact_dir),
        format!("$ pnpm install\n{filler}{SECRET}\n"),
    )
    .unwrap();
    let redactor = Redactor::default();
    redactor.learn(&Value::String(SECRET.to_string()));

    let text = evidence(&run, &redactor).await;

    // Cut first, the line would end in the secret's first ten characters.
    assert!(!text.contains(&SECRET[..10]), "{text}");
    assert!(text.contains(&format!("{filler}[redacted]")), "{text}");
}
