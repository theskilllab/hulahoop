//! Releases are derived from a recorded base line and tags. Each test records
//! a line of commits `c1..cN` (position = N) and makes tasks Done with their
//! `merge_revision` on it.

use super::*;
use crate::db::now_rfc3339;
use crate::services::projects::NewProject;
use crate::services::repos::NewRepo;
use crate::services::testing::TestDb;
use crate::services::{MilestoneService, ProjectService, RepoService};
use crate::tenancy::PROJECT_COLORS;

mod history;
mod releases;
mod version;

/// A database with one project and its repository `app` on base `main`.
struct Fixture {
    db: TestDb,
    workspace: Uuid,
    project: Uuid,
    repo: Uuid,
    next_number: i64,
}

impl Fixture {
    async fn new() -> Fixture {
        let (db, workspace) = TestDb::new("releases").await;
        let project = Uuid::now_v7();
        let mut tx = db.pool.begin().await.unwrap();
        ProjectService::create_in(
            &mut tx,
            NewProject {
                id: project,
                workspace_id: workspace,
                name: "Bali",
                prefix: "BAL",
                color: PROJECT_COLORS[0],
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let repo = RepoService::new(&db)
            .create(NewRepo {
                project_id: project,
                name: "app",
                remote_url: "/tmp/app",
                vcs: "jj",
                base_bookmark: "main",
            })
            .await
            .unwrap();
        Fixture {
            db,
            workspace,
            project,
            repo,
            next_number: 1,
        }
    }

    /// Record the line `c1..c<length>` and `tags`, as a first fetch does.
    async fn record(&self, length: i64, tags: &[(&str, i64)]) {
        let commits: Vec<String> = (1..=length).map(commit).collect();
        let tags: Vec<RecordedTag> = tags.iter().map(|(name, at)| tag(name, *at)).collect();
        ReleaseHistoryService::new(&self.db)
            .record(self.repo, 1, &commits, &tags)
            .await
            .unwrap();
    }

    /// A Done task of the repository merged as `merge` (none recorded when
    /// `None`), returning its key.
    async fn done(&mut self, merge: Option<String>) -> String {
        self.task("done", merge, None).await
    }

    /// A task of the repository in `status`, merged as `merge`, filed under
    /// `milestone`.
    async fn task(
        &mut self,
        status: &str,
        merge: Option<String>,
        milestone: Option<Uuid>,
    ) -> String {
        let number = self.next_number;
        self.next_number += 1;
        let key = format!("BAL-{number}");
        let now = now_rfc3339();
        sqlx::query(
            "insert into issues (id, workspace_id, project_id, repo_id, milestone_id, issue_key, number, title, status, merge_revision, created_at, updated_at)
             values (?, ?, ?, ?, ?, ?, ?, 'Task', ?, ?, ?, ?)",
        )
        .bind(Uuid::now_v7())
        .bind(self.workspace)
        .bind(self.project)
        .bind(self.repo)
        .bind(milestone)
        .bind(&key)
        .bind(number)
        .bind(status)
        .bind(merge)
        .bind(&now)
        .bind(&now)
        .execute(&self.db.pool)
        .await
        .unwrap();
        key
    }

    async fn milestone(&self, title: &str) -> Uuid {
        MilestoneService::new(&self.db)
            .create(self.workspace, None, title.into(), String::new(), None)
            .await
            .unwrap()
            .id
    }

    async fn read(&self) -> RepoReleases {
        ReleaseService::new(&self.db).read(self.repo).await.unwrap()
    }
}

/// The commit at `position` on the test line: 40 hex characters whose first
/// seven differ between positions, so a short prefix names one commit.
fn commit(position: i64) -> String {
    format!("{position:07x}{}", "a".repeat(33))
}

fn tag(name: &str, position: i64) -> RecordedTag {
    RecordedTag {
        name: name.into(),
        revision: commit(position),
        tagged_at: Some("2026-12-01T10:00:00Z".into()),
    }
}

/// The task keys a list holds, in its order.
fn keys(tasks: &[ReleaseTask]) -> Vec<String> {
    tasks
        .iter()
        .map(|task| task.issue.issue_key.clone())
        .collect()
}

/// The release named `name`; a missing one fails the test.
fn release<'r>(releases: &'r RepoReleases, name: &str) -> &'r ReleaseTag {
    releases
        .releases
        .iter()
        .find(|release| release.tag == name)
        .unwrap_or_else(|| panic!("no release {name} in {:?}", tag_names(releases)))
}

fn tag_names(releases: &RepoReleases) -> Vec<String> {
    releases.releases.iter().map(|r| r.tag.clone()).collect()
}
