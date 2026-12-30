//! Everything quarry remembers between runs, in one SQLite file.

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::ai::Review;
use crate::config::Config;
use crate::issues::Issue;
use crate::rank::Candidate;
use crate::track::{News, Work};

const TABLES: &str = "
CREATE TABLE IF NOT EXISTS settings (
    name TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS feeds (
    name TEXT PRIMARY KEY,
    fetched_at TEXT NOT NULL,
    candidates TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS skipped (
    repo TEXT NOT NULL,
    number INTEGER NOT NULL,
    PRIMARY KEY (repo, number)
);
CREATE TABLE IF NOT EXISTS reviews (
    issue TEXT PRIMARY KEY,
    issue_updated_at TEXT NOT NULL,
    review TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS work (
    issue TEXT PRIMARY KEY,
    data TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS news (
    id TEXT PRIMARY KEY,
    issue TEXT NOT NULL,
    text TEXT NOT NULL,
    found_at TEXT NOT NULL,
    seen INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS marks (
    repo TEXT NOT NULL COLLATE NOCASE,
    mark TEXT NOT NULL,
    PRIMARY KEY (repo, mark)
);
";

/// The name of the feed that is not a search.
pub const FOR_YOU: &str = "for-you";

pub struct Store {
    database: Connection,
}

/// A saved list of issues.
#[derive(Debug, Clone, PartialEq)]
pub struct Feed {
    pub fetched_at: DateTime<Utc>,
    pub candidates: Vec<Candidate>,
}

/// News that was saved earlier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedNews {
    pub issue: String,
    pub text: String,
    pub found_at: DateTime<Utc>,
    pub seen: bool,
}

/// A lasting choice about a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Pin,
    Block,
}

impl Mark {
    fn name(self) -> &'static str {
        match self {
            Mark::Pin => "pin",
            Mark::Block => "block",
        }
    }
}

impl Store {
    pub fn open(folder: &Path) -> Result<Self> {
        fs::create_dir_all(folder)
            .with_context(|| format!("could not create {}", folder.display()))?;
        let path = folder.join("quarry.db");
        let database = Connection::open(&path)
            .with_context(|| format!("could not open {}", path.display()))?;
        Self::prepare(database)
    }

    fn prepare(database: Connection) -> Result<Self> {
        // The background check may be writing while the app is open.
        database.busy_timeout(Duration::from_secs(5))?;
        database.execute_batch(TABLES).context("could not prepare the database")?;
        Ok(Self { database })
    }

    #[cfg(test)]
    pub fn in_memory() -> Self {
        Self::prepare(Connection::open_in_memory().unwrap()).unwrap()
    }

    pub fn setting(&self, name: &str) -> Result<Option<String>> {
        let value = self
            .database
            .query_row("SELECT value FROM settings WHERE name = ?1", [name], |row| row.get(0))
            .optional()?;
        Ok(value)
    }

    pub fn set_setting(&self, name: &str, value: &str) -> Result<()> {
        self.database.execute(
            "INSERT OR REPLACE INTO settings (name, value) VALUES (?1, ?2)",
            [name, value],
        )?;
        Ok(())
    }

    pub fn save_feed(&self, name: &str, feed: &Feed) -> Result<()> {
        let candidates = serde_json::to_string(&feed.candidates)?;
        self.database.execute(
            "INSERT INTO feeds (name, fetched_at, candidates) VALUES (?1, ?2, ?3)
             ON CONFLICT (name) DO UPDATE SET fetched_at = ?2, candidates = ?3",
            params![name, feed.fetched_at.to_rfc3339(), candidates],
        )?;
        Ok(())
    }

    /// A saved list with its reviews, without skipped issues, blocked projects
    /// and issues you already started.
    ///
    /// `None` when it was never saved, or was saved by a version of quarry
    /// that stored it differently. Either way it can simply be fetched again.
    pub fn feed(&self, name: &str) -> Result<Option<Feed>> {
        let row: Option<(String, String)> = self
            .database
            .query_row("SELECT fetched_at, candidates FROM feeds WHERE name = ?1", [name], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        let feed = row.and_then(|(fetched_at, candidates)| {
            Some(Feed {
                fetched_at: fetched_at.parse().ok()?,
                candidates: serde_json::from_str(&candidates).ok()?,
            })
        });
        let Some(mut feed) = feed else {
            return Ok(None);
        };
        let skipped = self.skipped()?;
        let blocked = self.marked(Mark::Block)?;
        let started: HashSet<String> = self.work()?.iter().map(Work::key).collect();
        feed.candidates.retain(|candidate| {
            let issue = &candidate.issue;
            !skipped.contains(&(issue.repo.clone(), issue.number))
                && !started.contains(&issue.key())
                && !blocked.iter().any(|repo| repo.eq_ignore_ascii_case(&issue.repo))
        });
        for candidate in &mut feed.candidates {
            if let Some(review) = self.review(&candidate.issue)? {
                candidate.apply_review(review);
            }
        }
        Ok(Some(feed))
    }

    pub fn save_review(&self, issue: &Issue, review: &Review) -> Result<()> {
        self.database.execute(
            "INSERT OR REPLACE INTO reviews VALUES (?1, ?2, ?3)",
            params![issue.key(), issue.updated_at.to_rfc3339(), serde_json::to_string(review)?],
        )?;
        Ok(())
    }

    /// The saved review, unless the issue has changed since.
    fn review(&self, issue: &Issue) -> Result<Option<Review>> {
        let review: Option<String> = self
            .database
            .query_row(
                "SELECT review FROM reviews WHERE issue = ?1 AND issue_updated_at = ?2",
                [issue.key(), issue.updated_at.to_rfc3339()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(review.and_then(|text| serde_json::from_str(&text).ok()))
    }

    pub fn remove_feed(&self, name: &str) -> Result<()> {
        self.database.execute("DELETE FROM feeds WHERE name = ?1", [name])?;
        Ok(())
    }

    /// Saved searches, oldest first.
    pub fn searches(&self) -> Result<Vec<String>> {
        let mut query =
            self.database.prepare("SELECT name FROM feeds WHERE name != ?1 ORDER BY rowid")?;
        let names = query.query_map([FOR_YOU], |row| row.get(0))?;
        Ok(names.collect::<Result<_, _>>()?)
    }

    pub fn skip(&self, repo: &str, number: u32) -> Result<()> {
        self.database
            .execute("INSERT OR IGNORE INTO skipped VALUES (?1, ?2)", params![repo, number])?;
        Ok(())
    }

    fn skipped(&self) -> Result<HashSet<(String, u32)>> {
        let mut query = self.database.prepare("SELECT repo, number FROM skipped")?;
        let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Adds an issue, unless it is already there. Returns whether it was new.
    pub fn add_work(&self, work: &Work) -> Result<bool> {
        let data = serde_json::to_string(work)?;
        let added = self
            .database
            .execute("INSERT OR IGNORE INTO work VALUES (?1, ?2)", [work.key(), data])?;
        Ok(added > 0)
    }

    /// Adds an issue you started, or updates it.
    pub fn save_work(&self, work: &Work) -> Result<()> {
        self.database.execute(
            "INSERT INTO work VALUES (?1, ?2) ON CONFLICT (issue) DO UPDATE SET data = ?2",
            [work.key(), serde_json::to_string(work)?],
        )?;
        Ok(())
    }

    /// Changes one started issue, if it is still there. The app and the
    /// background check may both do this, so it reads and writes in one go.
    pub fn update_work(&self, key: &str, change: impl FnOnce(&mut Work)) -> Result<()> {
        let transaction =
            Transaction::new_unchecked(&self.database, TransactionBehavior::Immediate)?;
        if let Some(mut work) = self.work()?.into_iter().find(|work| work.key() == key) {
            change(&mut work);
            self.save_work(&work)?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Saves news and returns only what was not known before.
    pub fn add_news(&self, news: Vec<News>, now: DateTime<Utc>) -> Result<Vec<News>> {
        let mut fresh = Vec::new();
        for item in news {
            let added = self.database.execute(
                "INSERT OR IGNORE INTO news (id, issue, text, found_at) VALUES (?1, ?2, ?3, ?4)",
                [&item.id, &item.issue, &item.text, &now.to_rfc3339()],
            )?;
            if added > 0 {
                fresh.push(item);
            }
        }
        Ok(fresh)
    }

    /// All news, newest first.
    pub fn news(&self) -> Result<Vec<SavedNews>> {
        let mut query = self.database.prepare(
            "SELECT issue, text, found_at, seen FROM news ORDER BY found_at DESC, rowid",
        )?;
        let rows = query.query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get::<_, String>(2)?, row.get(3)?))
        })?;
        rows.map(|row| {
            let (issue, text, found_at, seen) = row?;
            Ok(SavedNews { issue, text, found_at: found_at.parse()?, seen })
        })
        .collect()
    }

    pub fn mark_seen(&self, issue: &str) -> Result<()> {
        self.database.execute("UPDATE news SET seen = 1 WHERE issue = ?1", [issue])?;
        Ok(())
    }

    /// Issues you started, oldest first.
    pub fn work(&self) -> Result<Vec<Work>> {
        let mut query = self.database.prepare("SELECT data FROM work ORDER BY rowid")?;
        let rows = query.query_map([], |row| row.get::<_, String>(0))?;
        rows.map(|data| {
            serde_json::from_str(&data?).context("could not read the list of started issues")
        })
        .collect()
    }

    pub fn remove_work(&self, key: &str) -> Result<()> {
        self.database.execute("DELETE FROM work WHERE issue = ?1", [key])?;
        self.database.execute("DELETE FROM news WHERE issue = ?1", [key])?;
        Ok(())
    }

    pub fn mark(&self, repo: &str, mark: Mark) -> Result<()> {
        self.database
            .execute("INSERT OR IGNORE INTO marks VALUES (?1, ?2)", [repo, mark.name()])?;
        Ok(())
    }

    pub fn unmark(&self, repo: &str, mark: Mark) -> Result<()> {
        self.database
            .execute("DELETE FROM marks WHERE repo = ?1 AND mark = ?2", [repo, mark.name()])?;
        Ok(())
    }

    pub fn marked(&self, mark: Mark) -> Result<Vec<String>> {
        let mut query =
            self.database.prepare("SELECT repo FROM marks WHERE mark = ?1 ORDER BY repo")?;
        let names = query.query_map([mark.name()], |row| row.get(0))?;
        Ok(names.collect::<Result<_, _>>()?)
    }

    /// The settings file plus the pins and blocks made in the app.
    pub fn with_marks(&self, config: &Config) -> Result<Config> {
        let mut config = config.clone();
        config.pins.extend(self.marked(Mark::Pin)?);
        config.blocks.extend(self.marked(Mark::Block)?);
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::issues::samples::{issue, now, project};

    #[test]
    fn feeds_survive_a_round_trip() {
        let store = Store::in_memory();
        let candidate = Candidate::new(issue("a/b", 1), project("a/b"), now()).unwrap();
        let feed = Feed { fetched_at: now(), candidates: vec![candidate] };

        assert_eq!(store.feed(FOR_YOU).unwrap(), None);
        store.save_feed(FOR_YOU, &feed).unwrap();
        assert_eq!(store.feed(FOR_YOU).unwrap(), Some(feed));
    }

    #[test]
    fn feeds_from_another_version_are_fetched_again() {
        let store = Store::in_memory();
        store
            .database
            .execute("INSERT INTO feeds VALUES ('for-you', '2026-12-30T00:00:00Z', '[{}]')", [])
            .unwrap();
        assert_eq!(store.feed(FOR_YOU).unwrap(), None);
    }

    #[test]
    fn skipped_issues_and_blocked_projects_stay_hidden() {
        let store = Store::in_memory();
        let candidates = [("a/b", 1), ("a/b", 2), ("c/d", 1)]
            .into_iter()
            .filter_map(|(repo, number)| Candidate::new(issue(repo, number), project(repo), now()))
            .collect();
        store.save_feed("rust", &Feed { fetched_at: now(), candidates }).unwrap();

        store.skip("a/b", 2).unwrap();
        store.mark("C/D", Mark::Block).unwrap();
        let left = store.feed("rust").unwrap().unwrap().candidates;
        assert_eq!(left.iter().map(|c| c.issue.key()).collect::<Vec<_>>(), ["a/b#1"]);

        store.unmark("c/d", Mark::Block).unwrap();
        assert_eq!(store.feed("rust").unwrap().unwrap().candidates.len(), 2);
    }

    #[test]
    fn reviews_last_until_the_issue_changes() {
        let store = Store::in_memory();
        let mut candidate = Candidate::new(issue("a/b", 1), project("a/b"), now()).unwrap();
        let review = crate::ai::samples::review(crate::rank::Size::Small);
        store.save_review(&candidate.issue, &review).unwrap();

        let saved = |candidate: &Candidate| {
            let feed = Feed { fetched_at: now(), candidates: vec![candidate.clone()] };
            store.save_feed("rust", &feed).unwrap();
            store.feed("rust").unwrap().unwrap().candidates.remove(0).review
        };
        assert_eq!(saved(&candidate), Some(review));

        candidate.issue.updated_at = now();
        assert_eq!(saved(&candidate), None);
    }

    #[test]
    fn started_issues_leave_the_lists() {
        let store = Store::in_memory();
        let work = crate::track::samples::work("a/b", 1);
        let feed = Feed { fetched_at: now(), candidates: vec![work.candidate.clone()] };
        store.save_feed("rust", &feed).unwrap();

        store.save_work(&work).unwrap();
        store.save_work(&work).unwrap();
        assert_eq!(store.work().unwrap(), std::slice::from_ref(&work));
        assert!(store.feed("rust").unwrap().unwrap().candidates.is_empty());

        store.remove_work(&work.key()).unwrap();
        assert_eq!(store.feed("rust").unwrap().unwrap().candidates.len(), 1);
    }

    #[test]
    fn news_is_fresh_only_once() {
        let store = Store::in_memory();
        let news = || vec![News { id: "1".into(), issue: "a/b#1".into(), text: "merged".into() }];
        assert_eq!(store.add_news(news(), now()).unwrap(), news());
        assert_eq!(store.add_news(news(), now()).unwrap(), []);

        assert!(!store.news().unwrap()[0].seen);
        store.mark_seen("a/b#1").unwrap();
        assert!(store.news().unwrap()[0].seen);
    }

    #[test]
    fn adding_never_replaces_started_work() {
        let store = Store::in_memory();
        let started = crate::track::samples::work("a/b", 1);
        store.save_work(&started).unwrap();
        let saved = Work::saved(started.candidate.clone(), now());
        assert!(!store.add_work(&saved).unwrap());
        assert_eq!(store.work().unwrap(), [started]);
    }

    #[test]
    fn updating_keeps_other_changes_and_ignores_dropped_work() {
        let store = Store::in_memory();
        let work = crate::track::samples::work("a/b", 1);
        store.save_work(&work).unwrap();
        store.update_work("a/b#1", |work| work.pull_request = Some(3)).unwrap();
        store.update_work("a/b#1", |work| work.brief = "new".into()).unwrap();
        let saved = store.work().unwrap().remove(0);
        assert_eq!((saved.pull_request, saved.brief.as_str()), (Some(3), "new"));

        store.remove_work("a/b#1").unwrap();
        store.update_work("a/b#1", |work| work.pull_request = None).unwrap();
        assert!(store.work().unwrap().is_empty());
    }

    #[test]
    fn searches_keep_their_order_when_updated() {
        let store = Store::in_memory();
        let feed = Feed { fetched_at: now(), candidates: vec![] };
        for name in [FOR_YOU, "rust", "react", "rust"] {
            store.save_feed(name, &feed).unwrap();
        }
        assert_eq!(store.searches().unwrap(), ["rust", "react"]);
    }

    #[test]
    fn settings_can_be_changed() {
        let store = Store::in_memory();
        assert_eq!(store.setting("ai").unwrap(), None);
        store.set_setting("ai", "on").unwrap();
        store.set_setting("ai", "off").unwrap();
        assert_eq!(store.setting("ai").unwrap().as_deref(), Some("off"));
    }
}
