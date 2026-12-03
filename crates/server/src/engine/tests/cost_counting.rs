use super::*;
use crate::models::ListPrice;
use axum::routing;
use hulahoop_core::usage::Metrics;
use std::path::PathBuf;
use std::{env, fs};
use tokio::net::TcpListener;
use tokio::sync::Mutex;

const OPUS: ListPrice = ListPrice {
    input: 4.0,
    output: 20.0,
    cache_read: Some(0.2),
    cache_write: Some(5.0),
};

/// HUL-4 attempt 2: an Opus run cut off before its closing summary, with
/// almost everything it read coming from cache.
fn cut_off() -> Metrics {
    Metrics {
        input: 40,
        output: 272,
        cache_read: Some(925_380),
        cache_write: Some(54_858),
        measured: true,
        ..Metrics::default()
    }
}

#[test]
fn an_estimate_prices_the_cached_input_it_counted() {
    let (cost, source) = estimate(&cut_off(), Some((4.0, 20.0)), Some(OPUS)).unwrap();
    // 40 x $4 + 272 x $20 + 925,380 x $0.20 + 54,858 x $5, per million.
    assert!((cost - 0.464_966).abs() < 1e-6, "{cost}");
    assert_eq!(source, ESTIMATE_FROM_TOKENS);
}

#[test]
fn an_estimate_that_cannot_price_the_cache_says_so() {
    // No catalogue entry: only the two rates the run was queued with.
    let (cost, source) = estimate(&cut_off(), Some((4.0, 20.0)), None).unwrap();
    assert!((cost - 0.0056).abs() < 1e-6, "{cost}");
    assert_eq!(source, ESTIMATE_WITHOUT_CACHE);

    // A provider that publishes a read rate and no write rate.
    let partial = ListPrice {
        cache_write: None,
        ..OPUS
    };
    let (_, source) = estimate(&cut_off(), Some((4.0, 20.0)), Some(partial)).unwrap();
    assert_eq!(source, ESTIMATE_WITHOUT_CACHE);

    // With no cached input at all there is nothing left out.
    let fresh = Metrics {
        input: 1000,
        output: 100,
        cache_read: Some(0),
        cache_write: None,
        measured: true,
        ..Metrics::default()
    };
    let (cost, source) = estimate(&fresh, Some((4.0, 20.0)), None).unwrap();
    assert!((cost - 0.006).abs() < 1e-9);
    assert_eq!(source, ESTIMATE_FROM_TOKENS);
}

#[test]
fn nothing_is_estimated_without_tokens_or_without_a_price() {
    assert_eq!(
        estimate(&Metrics::default(), Some((4.0, 20.0)), Some(OPUS)),
        None
    );
    assert_eq!(estimate(&cut_off(), None, None), None);
}

/// A list like OpenCode Go's, served locally.
async fn models_listing() -> String {
    let app = axum::Router::new().route(
            "/v1/models",
            routing::get(|| async {
                axum::Json(serde_json::json!({ "object": "list", "data": [
                    { "id": "deepseek-v4.1-flash", "cost": {
                        "text": { "input": { "price": 0.15 }, "output": { "price": 0.6 } },
                        "multipliers": [{ "when": {
                            "utc_days": { "in": ["mon", "tue", "wed", "thu", "fri"] },
                            "any": [{ "all": [{ "utc_hours": { "gte": "06:00" } }, { "utc_hours": { "lt": "10:00" } }] }]
                        }, "factor": 2 }]
                    } },
                    { "id": "qwen3.8-flash", "cost": { "text": { "input": { "price": 0.15 }, "output": { "price": 0.47 } } } }
                ] }))
            }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{address}/v1/models")
}

async fn engine(tag: &str) -> (PathBuf, Engine) {
    let directory = env::temp_dir().join(format!("hulahoop-cost-{tag}-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    db.seed_local().await.unwrap();
    (directory, Engine::new(db))
}

#[tokio::test]
async fn peak_hours_are_read_for_opencode_go_models_only() {
    let (directory, mut engine) = engine("peaks").await;
    // A test engine reads nothing until it is told where.
    assert!(engine
        .peak_hours("opencode-go/deepseek-v4.1-flash")
        .await
        .is_empty());

    engine.opencode_models_url = models_listing().await;
    engine.opencode_peaks = Mutex::default();
    assert_eq!(
        engine
            .peak_hours("opencode-go/deepseek-v4.1-flash")
            .await
            .len(),
        1
    );
    assert!(engine
        .peak_hours("opencode-go/qwen3.8-flash")
        .await
        .is_empty());
    assert!(engine
        .peak_hours("anthropic/deepseek-v4.1-flash")
        .await
        .is_empty());
    assert!(engine.peak_hours("sonnet").await.is_empty());
    let _ = fs::remove_dir_all(directory);
}

#[tokio::test]
async fn a_list_that_cannot_be_read_leaves_costs_at_list_price() {
    let (directory, mut engine) = engine("unreachable").await;
    engine.opencode_models_url = "http://127.0.0.1:1/v1/models".to_string();
    assert!(engine
        .peak_hours("opencode-go/deepseek-v4.1-flash")
        .await
        .is_empty());
    let _ = fs::remove_dir_all(directory);
}

/// A Pi transcript with one message inside the double-price window and
/// one outside it, read through the same path a finished run takes.
#[tokio::test]
async fn a_run_in_peak_hours_is_counted_at_the_peak_price() {
    let (directory, mut engine) = engine("priced").await;
    engine.opencode_models_url = models_listing().await;
    let run_dir = directory.join("runs/r1");
    fs::create_dir_all(&run_dir).unwrap();
    // Friday 2026-11-20 at 07:15 UTC and at 15:00 UTC.
    let (peak, off_peak) = (1_795_158_900_000_i64, 1_795_186_800_000_i64);
    fs::write(
            run_dir.join("agent.jsonl"),
            format!(
                "{}\n{}\n",
                serde_json::json!({ "type": "message_end", "message": { "role": "assistant", "model": "deepseek-v4.1-flash", "timestamp": peak, "content": [], "usage": { "input": 1000, "output": 100, "cost": { "total": 0.01 } } } }),
                serde_json::json!({ "type": "message_end", "message": { "role": "assistant", "model": "deepseek-v4.1-flash", "timestamp": off_peak, "content": [], "usage": { "input": 1000, "output": 100, "cost": { "total": 0.01 } } } }),
            ),
        )
        .unwrap();

    let peaks = engine.peak_hours("opencode-go/deepseek-v4.1-flash").await;
    let priced = spent_metrics(&run_dir, None, peaks).await;
    assert!((priced.reported_cost_usd.unwrap() - 0.03).abs() < 1e-9);
    let flat = spent_metrics(&run_dir, None, Vec::new()).await;
    assert!((flat.reported_cost_usd.unwrap() - 0.02).abs() < 1e-9);
    assert_eq!(priced.output, flat.output);
    let _ = fs::remove_dir_all(directory);
}
