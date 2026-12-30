//! What we know about issues and the projects they belong to.

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// An open issue we might suggest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Issue {
    pub repo: String,
    pub number: u32,
    pub title: String,
    pub url: String,
    pub body: String,
    pub labels: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub assigned: bool,
    /// Someone already has an open pull request for it.
    pub has_open_pr: bool,
    pub comment_count: u32,
    /// The most recent comments, oldest first.
    pub comments: Vec<Comment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    pub author: String,
    pub is_bot: bool,
    pub body: String,
    pub created_at: DateTime<Utc>,
}

/// A project, and how it treats pull requests from outside its core team.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub description: String,
    pub language: Option<String>,
    pub stars: u32,
    pub archived: bool,
    /// Recently closed pull requests from outsiders, merged or not.
    pub outside_closed: u32,
    pub outside_merged: u32,
    pub median_merge_hours: Option<u32>,
}

/// Reads `owner/name#42` or a link to an issue, copied from anywhere on its
/// page. Returns the project's name and the issue's number.
pub fn parse_link(text: &str) -> Result<(String, u32)> {
    let text = text.trim();
    let path = text.trim_start_matches("https://").trim_start_matches("http://");
    let found = match path.trim_start_matches("www.").strip_prefix("github.com/") {
        Some(path) => {
            let mut parts = path.split(['/', '?', '#']);
            let (owner, name) = (parts.next(), parts.next());
            if parts.next() == Some("pull") {
                bail!("that is a pull request; use the link of its issue");
            }
            owner.zip(name).zip(parts.next()).map(|((o, n), number)| (format!("{o}/{n}"), number))
        }
        None => text.split_once('#').map(|(repo, number)| (repo.to_string(), number)),
    };
    found
        .filter(|(repo, _)| {
            repo.split_once('/').is_some_and(|(o, n)| !o.is_empty() && !n.is_empty())
        })
        .and_then(|(repo, number)| Some((repo, number.parse().ok()?)))
        .with_context(|| format!("{text:?} is not a link to a GitHub issue"))
}

impl Issue {
    /// How the issue is named everywhere, such as `tokio-rs/tokio#42`.
    pub fn key(&self) -> String {
        format!("{}#{}", self.repo, self.number)
    }

    pub fn has_label(&self, words: &[&str]) -> bool {
        self.labels.iter().any(|label| {
            let label = label.to_lowercase();
            words.iter().any(|word| label.contains(word))
        })
    }
}

impl Project {
    /// The share of outside pull requests that got merged, from 0 to 1.
    /// `None` when there are too few to judge.
    pub fn merge_rate(&self) -> Option<f64> {
        const ENOUGH: u32 = 5;
        (self.outside_closed >= ENOUGH)
            .then(|| f64::from(self.outside_merged) / f64::from(self.outside_closed))
    }

    pub fn merge_summary(&self) -> String {
        match self.merge_rate() {
            Some(rate) => format!("{:.0}% of outside PRs merged", rate * 100.0),
            None => String::from("too few outside PRs to judge"),
        }
    }

    pub fn language_name(&self) -> &str {
        self.language.as_deref().unwrap_or("no language")
    }
}

/// Sample values shared by tests across the crate.
#[cfg(test)]
pub mod samples {
    use super::*;

    pub fn now() -> DateTime<Utc> {
        "2026-12-30T12:00:00Z".parse().unwrap()
    }

    pub fn issue(repo: &str, number: u32) -> Issue {
        Issue {
            repo: repo.into(),
            number,
            title: format!("Issue {number}"),
            url: format!("https://github.com/{repo}/issues/{number}"),
            body: "Something breaks when the config is empty.".into(),
            labels: vec![],
            created_at: "2026-12-20T00:00:00Z".parse().unwrap(),
            updated_at: "2026-12-25T00:00:00Z".parse().unwrap(),
            assigned: false,
            has_open_pr: false,
            comment_count: 0,
            comments: vec![],
        }
    }

    pub fn project(name: &str) -> Project {
        Project {
            name: name.into(),
            description: "A project".into(),
            language: Some("Rust".into()),
            stars: 5_000,
            archived: false,
            outside_closed: 20,
            outside_merged: 12,
            median_merge_hours: Some(30),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_read_however_they_were_copied() {
        for link in [
            "https://github.com/acme/tool.rs/issues/42",
            " github.com/acme/tool.rs/issues/42/ ",
            "https://www.github.com/acme/tool.rs/issues/42?tab=x#issuecomment-1",
            "acme/tool.rs#42",
        ] {
            assert_eq!(parse_link(link).unwrap(), ("acme/tool.rs".into(), 42), "{link}");
        }
        for bad in ["", "42", "acme#42", "/#42", "https://github.com/acme/tool", "a/b#x"] {
            assert!(parse_link(bad).is_err(), "{bad}");
        }
        let error = parse_link("https://github.com/acme/tool/pull/7").unwrap_err();
        assert!(error.to_string().contains("pull request"));
    }

    #[test]
    fn merge_rate_needs_enough_pull_requests() {
        let mut project = samples::project("a/b");
        assert_eq!(project.merge_rate(), Some(0.6));

        project.outside_closed = 4;
        assert_eq!(project.merge_rate(), None);
    }

    #[test]
    fn labels_match_in_any_case() {
        let mut issue = samples::issue("a/b", 1);
        issue.labels = vec!["Good First Issue".into()];

        assert!(issue.has_label(&["good first"]));
        assert!(!issue.has_label(&["bug"]));
    }
}
