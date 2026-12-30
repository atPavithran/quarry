//! The issues you have started, and what is worth telling you about them.
//!
//! Plain logic on values: `nudge.rs` does the fetching and notifying.

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::rank::Candidate;

/// An issue you are working on, or want to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Work {
    pub candidate: Candidate,
    /// Both are empty until the issue is set up.
    pub folder: PathBuf,
    pub branch: String,
    pub stage: Stage,
    pub pull_request: Option<u32>,
    pub started_at: DateTime<Utc>,
    /// What to know before starting, as Markdown.
    pub brief: String,
}

/// In the order they are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Stage {
    /// Saved, but not forked or cloned yet.
    Saved,
    Started,
    InReview,
    Merged,
}

impl Stage {
    pub fn name(self) -> &'static str {
        match self {
            Stage::Saved => "Not started",
            Stage::Started => "Working on",
            Stage::InReview => "Pull request open",
            Stage::Merged => "Merged",
        }
    }
}

impl Work {
    /// An issue to remember, with nothing set up.
    pub fn saved(candidate: Candidate, now: DateTime<Utc>) -> Self {
        Self {
            candidate,
            folder: PathBuf::new(),
            branch: String::new(),
            stage: Stage::Saved,
            pull_request: None,
            started_at: now,
            brief: String::new(),
        }
    }

    pub fn raised(&mut self, pull_request: u32) {
        self.stage = Stage::InReview;
        self.pull_request = Some(pull_request);
    }

    pub fn is_set_up(&self) -> bool {
        !self.branch.is_empty()
    }

    pub fn key(&self) -> String {
        self.candidate.issue.key()
    }

    /// `changes` is `None` while the folder has not been looked at.
    pub fn next_step(&self, changes: Option<&Changes>) -> Step {
        let is_committed = changes.is_some_and(|c| !c.commits.is_empty() && c.files.is_empty());
        match self.stage {
            Stage::Saved => Step::SetUp,
            Stage::Started if is_committed => Step::Raise,
            Stage::Started => Step::HandOff,
            Stage::InReview if changes.is_some_and(|c| c.unpushed > 0) => Step::Push,
            Stage::InReview | Stage::Merged => Step::Wait,
        }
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

/// What is in an issue's folder, compared with the project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    /// Your commits, newest first.
    pub commits: Vec<String>,
    /// Files that are changed but not committed.
    pub files: Vec<String>,
    /// How many of the commits are not on GitHub yet.
    pub unpushed: usize,
}

/// What to do next, which is what enter does on the issue's page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    SetUp,
    HandOff,
    /// Open a pull request.
    Raise,
    /// Add new commits to the open pull request.
    Push,
    Wait,
}

/// What GitHub says about a started issue right now.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub issue_is_open: bool,
    pub issue_comments: Vec<Remark>,
    /// Your newest pull request from the issue's branch.
    pub pull: Option<Pull>,
    /// Open pull requests by other people that mention the issue.
    pub rivals: Vec<(u32, String)>,
}

#[derive(Debug, Clone)]
pub struct Pull {
    pub number: u32,
    pub state: PullState,
    /// The commit the checks ran on.
    pub commit: String,
    pub checks_failed: bool,
    pub comments: Vec<Remark>,
    pub reviews: Vec<(Remark, Verdict)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PullState {
    Open,
    Merged,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Approved,
    ChangesRequested,
    Commented,
}

/// A comment or review.
#[derive(Debug, Clone)]
pub struct Remark {
    pub id: String,
    pub author: String,
    pub is_bot: bool,
    pub is_maintainer: bool,
    pub at: DateTime<Utc>,
}

/// Something that happened to a started issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct News {
    /// The same event always gets the same id, so it is told only once.
    pub id: String,
    pub issue: String,
    pub text: String,
}

/// The stage and pull request a snapshot leads to.
pub fn progress(work: &Work, snapshot: &Snapshot) -> (Stage, Option<u32>) {
    match &snapshot.pull {
        Some(pull) if pull.state == PullState::Merged => (Stage::Merged, Some(pull.number)),
        Some(pull) if pull.state == PullState::Open => (Stage::InReview, Some(pull.number)),
        _ if work.is_set_up() => (Stage::Started, None),
        _ => (Stage::Saved, None),
    }
}

/// Everything worth knowing in a snapshot, including things told before.
pub fn news(work: &Work, snapshot: &Snapshot, me: &str) -> Vec<News> {
    let issue = work.key();
    let mut found = Vec::new();
    let mut tell = |id: String, text: String| {
        found.push(News { id: format!("{issue} {id}"), issue: issue.clone(), text });
    };
    let is_new =
        |remark: &Remark| !remark.is_bot && remark.author != me && remark.at > work.started_at;

    for remark in snapshot.issue_comments.iter().filter(|r| is_new(r) && r.is_maintainer) {
        tell(format!("comment {}", remark.id), format!("{} replied on the issue", remark.author));
    }
    for (number, author) in &snapshot.rivals {
        tell(format!("rival {number}"), format!("{author} opened a pull request too: #{number}"));
    }

    let Some(pull) = &snapshot.pull else {
        if !snapshot.issue_is_open {
            tell("issue closed".into(), "the issue was closed".into());
        }
        return found;
    };
    let number = pull.number;
    for remark in pull.comments.iter().filter(|remark| is_new(remark)) {
        tell(
            format!("comment {}", remark.id),
            format!("{} commented on your pull request", remark.author),
        );
    }
    for (remark, verdict) in pull.reviews.iter().filter(|(remark, _)| is_new(remark)) {
        let what = match verdict {
            Verdict::Approved => "approved your pull request",
            Verdict::ChangesRequested => "asked for changes",
            Verdict::Commented => "reviewed your pull request",
        };
        tell(format!("review {}", remark.id), format!("{} {what}", remark.author));
    }
    match pull.state {
        PullState::Merged => {
            tell(format!("merged {number}"), "your pull request was merged".into())
        }
        PullState::Closed => {
            tell(format!("closed {number}"), "your pull request was closed without merging".into());
        }
        PullState::Open if pull.checks_failed => {
            tell(format!("checks {}", pull.commit), "checks failed on your pull request".into());
        }
        PullState::Open => {}
    }
    found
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

#[cfg(test)]
mod tests {
    use chrono::Duration;

    use super::*;

    fn remark(author: &str, hours_after_start: i64) -> Remark {
        Remark {
            id: format!("{author}{hours_after_start}"),
            author: author.into(),
            is_bot: false,
            is_maintainer: true,
            at: samples::work("a/b", 1).started_at + Duration::hours(hours_after_start),
        }
    }

    fn pull(state: PullState) -> Pull {
        Pull {
            number: 9,
            state,
            commit: "abc".into(),
            checks_failed: false,
            comments: vec![],
            reviews: vec![],
        }
    }

    fn texts(snapshot: &Snapshot) -> Vec<String> {
        let found = news(&samples::work("a/b", 1), snapshot, "me");
        found.into_iter().map(|news| news.text).collect()
    }

    #[test]
    fn only_new_replies_from_maintainers_count() {
        let mut passer_by = remark("visitor", 1);
        passer_by.is_maintainer = false;
        let mut bot = remark("robot", 1);
        bot.is_bot = true;
        let snapshot = Snapshot {
            issue_is_open: true,
            issue_comments: vec![
                remark("early", -1),
                remark("me", 1),
                passer_by,
                bot,
                remark("ann", 1),
            ],
            ..Snapshot::default()
        };
        assert_eq!(texts(&snapshot), ["ann replied on the issue"]);
    }

    #[test]
    fn a_pull_request_moves_through_its_stages() {
        let work = samples::work("a/b", 1);
        let mut snapshot = Snapshot { issue_is_open: true, ..Snapshot::default() };
        assert_eq!(progress(&work, &snapshot), (Stage::Started, None));

        let mut open = pull(PullState::Open);
        open.checks_failed = true;
        open.reviews = vec![(remark("ann", 2), Verdict::ChangesRequested)];
        snapshot.pull = Some(open);
        assert_eq!(progress(&work, &snapshot), (Stage::InReview, Some(9)));
        assert_eq!(
            texts(&snapshot),
            ["ann asked for changes", "checks failed on your pull request"]
        );

        snapshot.pull = Some(pull(PullState::Merged));
        snapshot.issue_is_open = false;
        assert_eq!(progress(&work, &snapshot), (Stage::Merged, Some(9)));
        assert_eq!(texts(&snapshot), ["your pull request was merged"]);

        snapshot.pull = Some(pull(PullState::Closed));
        assert_eq!(progress(&work, &snapshot), (Stage::Started, None), "you can try again");

        let saved = Work::saved(work.candidate, work.started_at);
        assert_eq!(progress(&saved, &snapshot), (Stage::Saved, None));
    }

    #[test]
    fn the_next_step_follows_the_work() {
        let mut work = samples::work("a/b", 1);
        let mut changes = Changes::default();
        assert_eq!(work.next_step(None), Step::HandOff);
        assert_eq!(work.next_step(Some(&changes)), Step::HandOff);

        changes = Changes { commits: vec!["Fix".into()], files: vec!["a".into()], unpushed: 1 };
        assert_eq!(work.next_step(Some(&changes)), Step::HandOff, "something is unfinished");
        changes.files.clear();
        assert_eq!(work.next_step(Some(&changes)), Step::Raise);

        work.stage = Stage::InReview;
        assert_eq!(work.next_step(Some(&changes)), Step::Push);
        changes.unpushed = 0;
        assert_eq!(work.next_step(Some(&changes)), Step::Wait);
    }

    #[test]
    fn competition_and_closed_issues_are_noticed() {
        let snapshot = Snapshot { rivals: vec![(12, "bob".into())], ..Snapshot::default() };
        assert_eq!(
            texts(&snapshot),
            ["bob opened a pull request too: #12", "the issue was closed"]
        );
    }

    #[test]
    fn new_commits_can_fail_again() {
        let failed = |commit: &str| {
            let pull = Pull { commit: commit.into(), checks_failed: true, ..pull(PullState::Open) };
            let snapshot = Snapshot { pull: Some(pull), ..Snapshot::default() };
            news(&samples::work("a/b", 1), &snapshot, "me").remove(0).id
        };
        assert_eq!(failed("abc"), failed("abc"));
        assert_ne!(failed("abc"), failed("def"));
    }
}
