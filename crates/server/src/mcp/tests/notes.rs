//! The note person tools are asked-only: a routine's Lumi can neither save
//! nor forget a note. Each refusal first makes the same kind of call from a
//! conversation, so it cannot pass against a tool that does not exist.

use crate::db::Db;
use crate::engine::Engine;
use crate::mcp::effects::ASKED_ONLY;
use crate::mcp::lumi_caller::{LumiAsk, Origin};
use crate::mcp::tools::{self, Kind};
use crate::mcp::{run_call, Caller, Touched};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

struct World {
    engine: Engine,
    workspace: Uuid,
    user: Uuid,
    directory: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

async fn world() -> World {
    let directory = env::temp_dir().join(format!("hulahoop-mcp-notes-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let user = db.local_user_id().await.unwrap();
    World {
        engine: Engine::new(db),
        workspace,
        user,
        directory,
    }
}

impl World {
    async fn call(
        &self,
        origin: Origin,
        name: &str,
        mut arguments: Value,
    ) -> anyhow::Result<Value> {
        let tool = tools::find(Kind::Person, name, false)
            .unwrap_or_else(|| panic!("{name} is a person tool"));
        if tool.params.iter().any(|param| param.name == "workspace") {
            arguments["workspace"] = json!(self.workspace.to_string());
        }
        let args = tools::validate(tool, Some(&arguments)).unwrap();
        let caller = Caller::Lumi {
            user: self.user,
            ask: LumiAsk {
                job: Uuid::now_v7(),
                workspace: self.workspace,
                origin,
            },
        };
        let mut touched = Touched::default();
        run_call(&self.engine, &caller, name, &args, &mut touched).await
    }

    async fn asked(&self, name: &str, arguments: Value) -> Value {
        self.call(Origin::Conversation, name, arguments)
            .await
            .unwrap_or_else(|error| panic!("{name} from a conversation: {error:#}"))
    }

    async fn refused(&self, name: &str, arguments: Value) {
        let error = self
            .call(Origin::Routine, name, arguments)
            .await
            .expect_err("a routine is refused");
        let message = format!("{error:#}");
        assert!(
            !message.contains("there is no tool named"),
            "{name}: {message}"
        );
        assert_eq!(message, ASKED_ONLY, "{name}");
    }

    async fn notes(&self) -> i64 {
        sqlx::query_scalar("select count(*) from memories")
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }
}

fn note(title: &str) -> Value {
    json!({"scope": "workspace", "kind": "fact", "title": title, "body": "It holds."})
}

/// Done when 5: a routine's Lumi is refused `save_note`; a conversation's
/// is not.
#[tokio::test]
async fn save_note_works_when_asked_and_is_refused_to_a_routine() {
    let w = world().await;
    let saved = w.asked("save_note", note("Asked for")).await;
    assert_eq!(saved["outcome"], "added", "{saved}");
    w.refused("save_note", note("Fired by a routine")).await;
    assert_eq!(w.notes().await, 1, "the routine saved nothing");
}

/// Done when 5: a routine's Lumi is refused `forget_note`; a conversation's
/// is not.
#[tokio::test]
async fn forget_note_works_when_asked_and_is_refused_to_a_routine() {
    let w = world().await;
    let first = w.asked("save_note", note("Forget me")).await;
    let second = w.asked("save_note", note("Keep me, routine")).await;
    let forgotten = w.asked("forget_note", json!({"id": first["id"]})).await;
    assert_eq!(forgotten["forgotten"], true, "{forgotten}");
    w.refused("forget_note", json!({"id": second["id"]})).await;
    assert_eq!(w.notes().await, 1, "the routine forgot nothing");
}
