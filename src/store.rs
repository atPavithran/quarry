//! Everything quarry remembers between runs, in one SQLite file.

use std::fs;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};

use crate::rank::Candidate;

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
            "INSERT OR REPLACE INTO feeds (name, fetched_at, candidates) VALUES (?1, ?2, ?3)",
            params![name, feed.fetched_at.to_rfc3339(), candidates],
        )?;
        Ok(())
    }

    /// `None` when it was never saved, or was saved by a version of quarry
    /// that stored it differently. Either way it can simply be fetched again.
    pub fn feed(&self, name: &str) -> Result<Option<Feed>> {
        let row: Option<(String, String)> = self
            .database
            .query_row("SELECT fetched_at, candidates FROM feeds WHERE name = ?1", [name], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        Ok(row.and_then(|(fetched_at, candidates)| {
            Some(Feed {
                fetched_at: fetched_at.parse().ok()?,
                candidates: serde_json::from_str(&candidates).ok()?,
            })
        }))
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
    fn settings_can_be_changed() {
        let store = Store::in_memory();
        assert_eq!(store.setting("ai").unwrap(), None);
        store.set_setting("ai", "on").unwrap();
        store.set_setting("ai", "off").unwrap();
        assert_eq!(store.setting("ai").unwrap().as_deref(), Some("off"));
    }
}
