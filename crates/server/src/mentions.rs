//! Comments people write on a task, and the `@` mentions in them.
//!
//! A mention is a way to get somebody's attention, never a way around the
//! workflow. `@Developer` on a stuck task gives the Developer the turn
//! WORKFLOWS.md already owes it in that status, and nothing more: an agent the
//! status does not name, a task that is blocked or done, a task with a turn in
//! flight all leave the mention as a note the agent reads next time it works
//! the task. Every mention says, in a short comment, which of those happened,
//! so nobody has to guess why an agent did or did not start.
//!
//! `@Lumi` asks Lumi about the task; the answer comes back as a comment.

use anyhow::Result;
use hulahoop_core::{AuthorType, IssueStatus};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::engine::Engine;
use crate::model::Issue;
use crate::services::comments::NewComment;
use crate::services::{AgentService, CommentService, IssueService, RunService, UserService};

/// One person a comment names. `kind` is `agent` or `lumi`; `id` is the
/// agent's uuid, or `lumi`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, async_graphql::SimpleObject)]
pub struct Mention {
    #[serde(rename = "type")]
    #[graphql(name = "type")]
    pub kind: String,
    pub id: String,
    pub name: String,
}

/// Who writes a comment through the app or a person tool.
pub(crate) enum Commenter {
    /// A person; `None` is the local user of a comment with no author.
    Person(Option<Uuid>),
    /// Lumi, acting for this person: the one a resume that follows the
    /// comment is made for. Storing and acting on mentions do not read it.
    Lumi { acts_for: Uuid },
}

/// A comment as stored: its id and the mentions kept on it.
pub(crate) struct Stored {
    pub id: Uuid,
    pub mentions: Vec<Mention>,
}

/// How many words after an `@` may make up one name. `@Test Author` is how
/// people write an agent called "Test Author"; three words covers every name a
/// team picks without swallowing the rest of the sentence.
const NAME_WORDS: usize = 3;

/// The words that follow each `@` in a comment, as candidates from longest to
/// shortest. An `@` inside a word (an email address) is not a mention.
pub fn mention_candidates(text: &str) -> Vec<Vec<String>> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    for (at, c) in chars.iter().enumerate() {
        if *c != '@' || (at > 0 && chars[at - 1].is_alphanumeric()) {
            continue;
        }
        let mut words = Vec::new();
        let mut index = at + 1;
        while words.len() < NAME_WORDS {
            let start = index;
            while index < chars.len() && is_name_char(chars[index]) {
                index += 1;
            }
            if index == start {
                break;
            }
            words.push(chars[start..index].iter().collect::<String>());
            // Only a single space continues a name; punctuation ends it.
            if index < chars.len() && chars[index] == ' ' {
                index += 1;
            } else {
                break;
            }
        }
        if words.is_empty() {
            continue;
        }
        let candidates = (1..=words.len())
            .rev()
            .map(|n| words[..n].concat())
            .collect();
        found.push(candidates);
    }
    found
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

/// How names compare: spaces and case are how people write, not identity, the
/// same rule `agent_for_name` uses.
fn normalize(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

impl Engine {
    /// A person's name. A comment with no author id predates user accounts and
    /// belongs to the local user, whatever that user is called now.
    async fn person_name(&self, user_id: Option<&str>) -> Result<String> {
        let id = match user_id.and_then(|raw| Uuid::parse_str(raw).ok()) {
            Some(id) => id,
            None => self.db.local_user_id().await?,
        };
        let name = UserService::new(&self.db)
            .find(id)
            .await?
            .map(|user| user.name);
        Ok(name.unwrap_or_else(|| "you".into()))
    }

    /// Who wrote a comment, as the thread shows it.
    pub async fn author_name(&self, author_type: &str, author_id: Option<&str>) -> Result<String> {
        if author_type == AuthorType::Human.as_str() {
            return self.person_name(author_id).await;
        }
        if author_id == Some("lumi") {
            return Ok("Lumi".into());
        }
        if let Some(id) = author_id.and_then(|raw| Uuid::parse_str(raw).ok()) {
            let agent = AgentService::new(&self.db).find(id).await?;
            if let Some(agent) = agent {
                return Ok(agent.name);
            }
        }
        Ok(author_type.to_string())
    }

    /// The agents and Lumi a comment names, each once, in the order written.
    pub async fn parse_mentions(&self, workspace_id: Uuid, text: &str) -> Result<Vec<Mention>> {
        let agents: Vec<(Uuid, String)> = AgentService::new(&self.db)
            .list(workspace_id)
            .await?
            .into_iter()
            .map(|agent| (agent.id, agent.name))
            .collect();
        let mut mentions: Vec<Mention> = Vec::new();
        for candidates in mention_candidates(text) {
            let found = candidates.iter().find_map(|candidate| {
                let wanted = normalize(candidate);
                if wanted == "lumi" {
                    return Some(Mention {
                        kind: "lumi".into(),
                        id: "lumi".into(),
                        name: "Lumi".into(),
                    });
                }
                agents
                    .iter()
                    .find(|(_, name)| normalize(name) == wanted)
                    .map(|(id, name)| Mention {
                        kind: "agent".into(),
                        id: id.to_string(),
                        name: name.clone(),
                    })
            });
            if let Some(mention) = found {
                if !mentions.iter().any(|m| m.id == mention.id) {
                    mentions.push(mention);
                }
            }
        }
        Ok(mentions)
    }

    /// A person's comment on a task. The comment is stored first, with the
    /// mentions it carries; then each mention is acted on and explained.
    pub async fn human_comment(
        &self,
        issue_id: Uuid,
        author: Option<Uuid>,
        body: &str,
    ) -> Result<Uuid> {
        self.human_said(issue_id, author, body, None).await
    }

    /// A person's comment that answers the comment `answers`, such as Lumi's
    /// question. Its mentions act as in any comment of a person.
    pub async fn human_answer(
        &self,
        issue_id: Uuid,
        author: Option<Uuid>,
        body: &str,
        answers: Uuid,
    ) -> Result<Uuid> {
        self.human_said(issue_id, author, body, Some(answers)).await
    }

    async fn human_said(
        &self,
        issue_id: Uuid,
        author: Option<Uuid>,
        body: &str,
        answers: Option<Uuid>,
    ) -> Result<Uuid> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let by = Commenter::Person(author);
        let stored = self.store_comment(&issue, &by, body, answers).await?;
        self.act_on_mentions(&issue, &by, body, &stored.mentions)
            .await?;
        // A comment that names no agent starts no turn of its own: a run the
        // workflow queued in the same instant is not its reply.
        if stored
            .mentions
            .iter()
            .any(|mention| mention.kind == "agent")
        {
            self.started_by(issue_id, stored.id).await;
        }
        Ok(stored.id)
    }

    /// A comment Lumi writes through its `comment` tool, stored as Lumi's.
    /// Agent mentions in it act as in a person's comment; `@Lumi` is dropped,
    /// so Lumi never asks itself a question.
    pub async fn lumi_comment(&self, issue_id: Uuid, body: &str) -> Result<Uuid> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let by = Commenter::Lumi {
            acts_for: self.db.local_user_id().await?,
        };
        let stored = self.store_comment(&issue, &by, body, None).await?;
        self.act_on_mentions(&issue, &by, body, &stored.mentions)
            .await?;
        Ok(stored.id)
    }

    /// Stores a comment with the mentions it carries, acting on none of them.
    /// A person's comment is a human one that may answer `answers`; Lumi's is
    /// a server comment by `lumi`, which drops `@Lumi` and answers nothing.
    pub(crate) async fn store_comment(
        &self,
        issue: &Issue,
        by: &Commenter,
        body: &str,
        answers: Option<Uuid>,
    ) -> Result<Stored> {
        let mut mentions = self.parse_mentions(issue.workspace_id, body).await?;
        let id = match by {
            Commenter::Person(author) => {
                let author_id = author.map(|id| id.to_string());
                CommentService::new(&self.db)
                    .add(NewComment {
                        issue_id: issue.id,
                        author_type: AuthorType::Human.as_str(),
                        author_id: author_id.as_deref(),
                        body,
                        pinned: false,
                        run_id: None,
                        answers,
                        replies: None,
                    })
                    .await?
            }
            Commenter::Lumi { .. } => {
                mentions.retain(|mention| mention.kind != "lumi");
                self.comment(issue.id, AuthorType::Server, Some("lumi"), body, false)
                    .await?
            }
        };
        if !mentions.is_empty() {
            CommentService::new(&self.db)
                .set_mentions(id, &serde_json::to_string(&mentions)?)
                .await?;
        }
        Ok(Stored { id, mentions })
    }

    /// Acts on each mention of a stored comment and explains it in a server
    /// note. `@Lumi` asks as the person; a comment of Lumi's carries none.
    pub(crate) async fn act_on_mentions(
        &self,
        issue: &Issue,
        by: &Commenter,
        body: &str,
        mentions: &[Mention],
    ) -> Result<()> {
        for mention in mentions {
            let note = match (mention.kind.as_str(), by) {
                ("lumi", Commenter::Person(author)) => {
                    self.mention_lumi(issue, body, *author).await
                }
                ("lumi", Commenter::Lumi { .. }) => None,
                _ => self.mention_agent(issue.id, mention).await?,
            };
            if let Some(note) = note {
                self.comment(issue.id, AuthorType::Server, None, &note, false)
                    .await?;
            }
        }
        Ok(())
    }

    /// `@Lumi`: queue the question with the task attached. When Lumi cannot
    /// answer at all, the reason is the note, so the person is not left
    /// waiting for a reply that will never come. Lumi asks as the comment's
    /// author, or as the local user when the comment has none.
    async fn mention_lumi(
        &self,
        issue: &Issue,
        body: &str,
        author: Option<Uuid>,
    ) -> Option<String> {
        let context = format!("Task {}", issue.issue_key);
        let asked = async {
            let asked_by = match author {
                Some(author) => author,
                None => self.db.local_user_id().await?,
            };
            self.ask_lumi_about(
                issue.workspace_id,
                body,
                Some(&context),
                Some(issue.id),
                asked_by,
            )
            .await
        };
        match asked.await {
            Ok(_) => None,
            Err(error) => Some(format!("Lumi can't answer here: {error}")),
        }
    }

    /// `@Agent`: give the agent the turn the workflow owes it, when the task is
    /// waiting on nobody, and say what happened either way.
    async fn mention_agent(&self, issue_id: Uuid, mention: &Mention) -> Result<Option<String>> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let name = &mention.name;
        let status = issue.status_enum();
        let Ok(agent_id) = Uuid::parse_str(&mention.id) else {
            return Ok(None);
        };

        if let Some(run) = RunService::new(&self.db).live_on(issue_id).await? {
            let note = if run.agent_id == agent_id {
                format!(
                    "Notified {name}: it is working on this now and will see this on its next turn"
                )
            } else {
                format!("Notified {name}: it will see this on its next turn")
            };
            return Ok(Some(note));
        }
        if status == IssueStatus::Blocked || status.is_terminal() {
            return Ok(Some(format!(
                "Notified {name}: the task is {}, so nothing starts; it will see this when it next works the task",
                status.title()
            )));
        }
        if !self.status_names_agent(&issue, agent_id).await? {
            return Ok(Some(format!(
                "{name} has no turn in {} per WORKFLOWS.md; it will see this when it next works the task",
                status.title()
            )));
        }

        // The status owes this agent a turn: forget that it was served, and
        // let the ordinary dispatch decide, so the turn cap and the queue
        // order still apply.
        let mut served: Vec<String> = serde_json::from_str(&issue.turn_served).unwrap_or_default();
        served.retain(|id| *id != agent_id.to_string());
        IssueService::new(&self.db)
            .set_turn_served(issue_id, &serde_json::json!(served).to_string())
            .await?;
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        if let Err(error) = self.dispatch_if_agent_owns(&issue).await {
            return Ok(Some(format!(
                "Notified {name}, but its turn could not start: {error}"
            )));
        }
        let note = match RunService::new(&self.db).live_on(issue_id).await? {
            Some(started) if started.agent_id == agent_id => {
                format!("Notified {name}: starting its turn")
            }
            Some(_) => format!(
                "Notified {name}: another agent goes first per WORKFLOWS.md; {name} will see this on its turn"
            ),
            None => format!("Notified {name}: it will see this on its next turn"),
        };
        Ok(Some(note))
    }

    /// Whether the task's current status lists this agent in `Users:`. The
    /// queue the status was entered with wins; a task that predates the queue
    /// reads the document.
    pub(crate) async fn status_names_agent(&self, issue: &Issue, agent_id: Uuid) -> Result<bool> {
        let mut names: Vec<String> = serde_json::from_str(&issue.turn_queue).unwrap_or_default();
        if names.is_empty() {
            names = self
                .turn_agents(issue.workspace_id, issue.status_enum())
                .await?;
        }
        for name in names {
            if self.agent_for_name(issue.workspace_id, Some(&name)).await? == Some(agent_id) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates_run_longest_first_and_skip_emails() {
        let found = mention_candidates("ping @Test Author, and mail me@example.com or @lumi.");
        assert_eq!(
            found,
            vec![
                vec!["TestAuthor".to_string(), "Test".to_string()],
                vec!["lumi".to_string()],
            ]
        );
        assert!(mention_candidates("@ nobody").is_empty());
    }
}
