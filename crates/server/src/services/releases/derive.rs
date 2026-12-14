//! The rules that turn a recorded base line, its tags and the finished tasks
//! into releases. Plain data in and out; no database.
//!
//! Reachability is position on the base's first-parent line: a merge is in a
//! tag when both are on the line and the merge's position is not after the
//! tag's.

use super::version::TagVersion;
use crate::model::Issue;
use std::cmp::Ordering;

/// A tag that is a release: its commit is on the line and its name is a
/// version.
#[derive(Debug, Clone)]
pub struct Tagged {
    pub name: String,
    pub revision: String,
    pub position: i64,
    pub tagged_at: Option<String>,
    pub version: TagVersion,
}

/// A finished task and where its merge sits on the line, if it does.
#[derive(Debug, Clone)]
pub struct Merged {
    pub issue: Issue,
    pub revision: String,
    pub position: Option<i64>,
}

/// One release and the tasks it brought, as derived.
#[derive(Debug, Clone)]
pub struct Derived<'t> {
    pub tag: &'t Tagged,
    pub previous: Option<&'t Tagged>,
    pub tasks: Vec<&'t Merged>,
}

/// What a release at a position would hold.
#[derive(Debug, Clone)]
pub struct Preview<'t> {
    pub previous: Option<&'t Tagged>,
    pub suggested: Option<String>,
    pub tasks: Vec<&'t Merged>,
}

/// Put releases in their order: by position, a pre-release before a full
/// release on the same commit, then by name.
pub fn sort(tags: &mut [Tagged]) {
    tags.sort_by(order);
}

fn order(a: &Tagged, b: &Tagged) -> Ordering {
    a.position
        .cmp(&b.position)
        .then_with(|| b.version.is_prerelease().cmp(&a.version.is_prerelease()))
        .then_with(|| a.name.cmp(&b.name))
}

/// Every release with its tasks, oldest first. `tags` are in [`sort`] order.
/// A full release counts from the previous full release, so it holds what
/// the pre-releases before it held; a pre-release counts from the previous
/// release of either kind.
pub fn releases<'t>(tags: &'t [Tagged], merged: &'t [Merged]) -> Vec<Derived<'t>> {
    tags.iter()
        .enumerate()
        .map(|(at, tag)| {
            let previous = previous(&tags[..at], !tag.version.is_prerelease());
            Derived {
                tag,
                previous,
                tasks: between(merged, previous, tag.position),
            }
        })
        .collect()
}

/// The finished tasks after the last release of either kind, and those
/// whose merge is not on the line, last. With no release, every one.
pub fn unreleased<'t>(tags: &[Tagged], merged: &'t [Merged]) -> Vec<&'t Merged> {
    let last = tags.last().map(|tag| tag.position).unwrap_or(0);
    let (mut on_line, off_line): (Vec<&Merged>, Vec<&Merged>) = merged
        .iter()
        .filter(|task| task.position.is_none_or(|p| p > last))
        .partition(|task| task.position.is_some());
    on_line.extend(off_line);
    on_line
}

/// What a release at `position` would hold, counted from the last full
/// release at or before it, or from the last release of either kind when it
/// would be a pre-release.
pub fn preview<'t>(
    tags: &'t [Tagged],
    merged: &'t [Merged],
    position: i64,
    prerelease: bool,
) -> Preview<'t> {
    let reached: Vec<&Tagged> = tags.iter().filter(|t| t.position <= position).collect();
    let previous = reached
        .iter()
        .rev()
        .find(|tag| prerelease || !tag.version.is_prerelease())
        .copied();
    let last_full = reached
        .iter()
        .rev()
        .find(|tag| !tag.version.is_prerelease());
    Preview {
        previous,
        suggested: last_full.map(|tag| tag.version.next()),
        tasks: between(merged, previous, position),
    }
}

/// The next patch after the last full release; none without one.
pub fn suggested(tags: &[Tagged]) -> Option<String> {
    tags.iter()
        .rev()
        .find(|tag| !tag.version.is_prerelease())
        .map(|tag| tag.version.next())
}

/// The nearest release in `earlier`: a full one when `full`, else any.
fn previous(earlier: &[Tagged], full: bool) -> Option<&Tagged> {
    earlier
        .iter()
        .rev()
        .find(|tag| !full || !tag.version.is_prerelease())
}

/// Tasks merged on the line after `previous` and up to `position`.
fn between<'t>(merged: &'t [Merged], previous: Option<&Tagged>, position: i64) -> Vec<&'t Merged> {
    let after = previous.map(|tag| tag.position).unwrap_or(0);
    merged
        .iter()
        .filter(|task| task.position.is_some_and(|p| p > after && p <= position))
        .collect()
}
