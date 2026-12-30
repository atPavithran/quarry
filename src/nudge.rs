//! Checks on the issues in My work and tells you what changed.

use std::process::Command;

use anyhow::Result;
use chrono::Utc;

use crate::github;
use crate::process;
use crate::store::Store;
use crate::track::{self, News, Stage};

/// Looks at every issue that is not merged and returns what you were not told yet.
/// One that cannot be read is skipped, unless none can.
pub fn check(store: &Store) -> Result<Vec<News>> {
    let work: Vec<_> =
        store.work()?.into_iter().filter(|work| work.stage != Stage::Merged).collect();
    if work.is_empty() {
        return Ok(Vec::new());
    }
    let me = github::me()?.login;
    let mut fresh = Vec::new();
    let mut failures = Vec::new();
    for item in &work {
        let snapshot = match github::snapshot(item, &me) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                failures.push(error);
                continue;
            }
        };
        let (stage, pull_request) = track::progress(item, &snapshot);
        store.update_work(&item.key(), |work| {
            work.stage = stage;
            work.pull_request = pull_request;
            work.feedback = track::feedback(&snapshot, &me);
        })?;
        fresh.extend(store.add_news(track::news(item, &snapshot, &me), Utc::now())?);
    }
    match failures.pop() {
        Some(error) if failures.len() + 1 == work.len() => Err(error),
        _ => Ok(fresh),
    }
}

/// Shows a desktop notification, on systems that have `notify-send`.
pub fn notify(news: &News) -> Result<()> {
    let mut command = Command::new("notify-send");
    command.args(["--app-name=quarry", "--", &news.issue, &escape(&news.text)]);
    process::run(&mut command, None)?;
    Ok(())
}

/// Notification text may contain markup, so names must not look like it.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
