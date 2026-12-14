//! The base branch's line of commits and the mirror's tags, which a fetch
//! reports so the server can tell a repository's releases without running
//! a version-control tool itself.
//!
//! Both are read with `git`, whatever the mirror's kind: a jj mirror is
//! colocated, and `jj git fetch` brings the remote's tags into `refs/tags`.

use super::Vcs;
use anyhow::{Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use serde_json::{json, Value};

/// A tag in the mirror, peeled to the commit it names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Tag {
    /// The name below `refs/tags/`, such as `v0.1.3`.
    pub name: String,
    /// The commit the tag names, in full.
    pub revision: String,
    /// When the tag was made: the tagger's date for an annotated tag, the
    /// commit's for a lightweight one.
    pub tagged_at: Option<String>,
}

/// What the server already holds of the line: its newest commit and that
/// commit's position, 1 being the root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryHead {
    /// The newest commit the server stored.
    pub revision: String,
    /// Its position on the line.
    pub position: usize,
}

impl HistoryHead {
    /// The head a job spec's `history_head` names; none when it is null or
    /// malformed, which makes the fetch send the whole line.
    pub fn from_spec(value: &Value) -> Option<Self> {
        let revision = value["revision"].as_str()?.trim();
        let position = usize::try_from(value["position"].as_u64()?).ok()?;
        (!revision.is_empty()).then(|| HistoryHead {
            revision: revision.to_string(),
            position,
        })
    }
}

/// The part of `line` the server lacks, as the position of its first commit
/// and the commits from there on. When the server's head is not where it says
/// on the line (a first fetch, or the base's history rewritten) the whole line
/// goes, from position 1, and the server replaces what it had.
pub fn slice(line: Vec<String>, head: Option<&HistoryHead>) -> (usize, Vec<String>) {
    let known = head
        .filter(|head| head.position >= 1 && line.get(head.position - 1) == Some(&head.revision));
    match known {
        Some(head) => (head.position + 1, line[head.position..].to_vec()),
        None => (1, line),
    }
}

impl Vcs {
    /// The commits of `revision`'s first-parent line, oldest first. Following
    /// first parents only keeps a merged branch's own commits off the line:
    /// they were never the base.
    pub fn base_line(&self, revision: &str) -> Result<Vec<String>> {
        let output = self.run(
            &self.root,
            "git",
            &["rev-list", "--first-parent", "--reverse", revision, "--"],
        )?;
        Ok(output.lines().map(str::to_string).collect())
    }

    /// Every tag in the mirror that names a commit, by name. A tag of a tree
    /// or a blob is left out: it cannot be a release.
    pub fn tags(&self) -> Result<Vec<Tag>> {
        let format = "%(refname:strip=2)%00%(objecttype)%00%(objectname)\
                      %00%(*objecttype)%00%(*objectname)%00%(creatordate:iso-strict)";
        let output = self.run(
            &self.root,
            "git",
            &[
                "for-each-ref",
                "--sort=refname",
                &format!("--format={format}"),
                "refs/tags",
            ],
        )?;
        Ok(output.lines().filter_map(tag_line).collect())
    }

    /// The `history` a fetch reports for `revision`, the base it fetched:
    /// what of the line the server lacks after `head`, and every tag.
    pub fn history(&self, revision: &str, head: Option<&HistoryHead>) -> Result<Value> {
        let line = self
            .base_line(revision)
            .with_context(|| format!("reading the line of {revision}"))?;
        let tags = self.tags().context("reading the tags")?;
        let (from, commits) = slice(line, head);
        Ok(json!({ "from": from, "commits": commits, "tags": tags }))
    }
}

/// One line of `for-each-ref`: a tag, or nothing when it names no commit.
fn tag_line(line: &str) -> Option<Tag> {
    let fields: Vec<&str> = line.split('\0').collect();
    let [name, kind, object, peeled_kind, peeled, date] = fields[..] else {
        return None;
    };
    let revision = match (kind, peeled_kind) {
        ("commit", _) => object,
        ("tag", "commit") => peeled,
        _ => return None,
    };
    Some(Tag {
        name: name.to_string(),
        revision: revision.to_string(),
        tagged_at: in_utc(date.trim()),
    })
}

/// git's strict ISO date in UTC, so every tag's date reads alike whatever
/// the zone it was made in. Nothing when git gave no date it can be read as.
fn in_utc(date: &str) -> Option<String> {
    let parsed = DateTime::parse_from_rfc3339(date).ok()?;
    Some(
        parsed
            .with_timezone(&Utc)
            .to_rfc3339_opts(SecondsFormat::Secs, true),
    )
}
