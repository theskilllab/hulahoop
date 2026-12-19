//! A question Lumi leaves on a task for a person, and the person's answer.
//! The question never blocks the task: asking and answering change no status
//! and start no run, so `gate.rs` is not involved.

use super::Engine;
use crate::model::Issue;
use crate::services::comments::NewComment;
use crate::services::{CommentService, IssueService};
use anyhow::{bail, Result};
use hulahoop_core::AuthorType;
use sea_orm::TransactionTrait;
use uuid::Uuid;

/// The longest question Lumi may leave, in bytes.
const QUESTION_LIMIT: usize = 4096;

/// How much of the open question a refused second ask quotes, in characters.
const QUOTED: usize = 200;

impl Engine {
    /// Lumi's question on a task; returns the question comment's id. Refused
    /// while another question of Lumi's is open on the task, so a routine that
    /// runs every day does not ask the same thing every day.
    pub async fn ask_for_lumi(&self, issue_id: Uuid, question: &str) -> Result<Uuid> {
        let question = question.trim();
        if question.is_empty() {
            bail!("a question needs words");
        }
        if question.len() > QUESTION_LIMIT {
            bail!("a question is at most {QUESTION_LIMIT} bytes");
        }
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        if issue.status_enum().is_terminal() {
            bail!(
                "{} is finished; Lumi asks only about a task that is still open",
                issue.issue_key
            );
        }
        let write = self.db.orm.begin().await?;
        let id = CommentService::add_in(
            &write,
            NewComment {
                issue_id,
                author_type: AuthorType::Server.as_str(),
                author_id: Some("lumi"),
                body: question,
                pinned: false,
                run_id: None,
                answers: None,
                replies: None,
            },
        )
        .await?;
        if !IssueService::claim_lumi_question_in(&write, issue_id, id).await? {
            write.rollback().await?;
            bail!(self.already_asked(&issue).await?);
        }
        write.commit().await?;
        Ok(id)
    }

    /// A person's answer to the task's open Lumi question, stored as their
    /// comment answering it; returns the answer comment's id. The question is
    /// closed first, so two people answering at once cannot both answer it.
    pub async fn answer_lumi_question(
        &self,
        issue_id: Uuid,
        answer: &str,
        actor: Option<Uuid>,
    ) -> Result<Uuid> {
        let answer = answer.trim();
        if answer.is_empty() {
            bail!("an answer needs words");
        }
        let issues = IssueService::new(&self.db);
        let issue = issues.get(issue_id).await?;
        let not_open = || format!("Lumi has no open question on {}", issue.issue_key);
        let Some(question) = issue.lumi_question_id else {
            bail!(not_open());
        };
        if !issues.release_lumi_question(issue_id, question).await? {
            bail!(not_open());
        }
        match self.human_answer(issue_id, actor, answer, question).await {
            Ok(id) => Ok(id),
            Err(error) => {
                issues.restore_lumi_question(issue_id, question).await?;
                Err(error)
            }
        }
    }

    /// The refusal of a second question on `issue`, quoting the open one.
    async fn already_asked(&self, issue: &Issue) -> Result<String> {
        let fresh = IssueService::new(&self.db).get(issue.id).await?;
        let open = match fresh.lumi_question_id {
            Some(id) => CommentService::new(&self.db).find(id).await?,
            None => None,
        };
        let key = &issue.issue_key;
        let Some(open) = open else {
            return Ok(format!("Lumi already has a question open on {key}"));
        };
        let quoted: String = open.body.chars().take(QUOTED).collect();
        Ok(format!(
            "Lumi already has a question open on {key}, asked {}: \"{quoted}\". It waits in the Inbox; read_comments shows the answer once there is one.",
            open.created_at.to_rfc3339()
        ))
    }
}
