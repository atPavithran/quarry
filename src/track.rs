//! The issues you have started.

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::rank::Candidate;

/// An issue you are working on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Work {
    pub candidate: Candidate,
    pub folder: PathBuf,
    pub branch: String,
    pub stage: Stage,
    pub pull_request: Option<u32>,
    pub started_at: DateTime<Utc>,
    /// What to know before starting, as Markdown.
    pub brief: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    Started,
}

impl Stage {
    pub fn name(self) -> &'static str {
        match self {
            Stage::Started => "Working on",
        }
    }
}

impl Work {
    pub fn key(&self) -> String {
        self.candidate.issue.key()
    }

    /// The pull request once there is one, otherwise the issue.
    pub fn url(&self) -> String {
        match self.pull_request {
            Some(number) => {
                format!("https://github.com/{}/pull/{number}", self.candidate.issue.repo)
            }
            None => self.candidate.issue.url.clone(),
        }
    }
}

#[cfg(test)]
pub mod samples {
    use super::*;
    use crate::issues::samples::{issue, now, project};

    pub fn work(repo: &str, number: u32) -> Work {
        Work {
            candidate: Candidate::new(issue(repo, number), project(repo), now()).unwrap(),
            folder: "/home/me/Projects/oss/acme__tool".into(),
            branch: format!("issue-{number}"),
            stage: Stage::Started,
            pull_request: None,
            started_at: now(),
            brief: "# A brief\n\nRead CONTRIBUTING.md first.".into(),
        }
    }
}
