//! Decides which issues are worth showing, and in what order.
//!
//! Everything here is plain logic on values: no network, files or clock.

use std::collections::HashMap;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::ai::Review;
use crate::issues::{Comment, Issue, Project};

/// Whether someone else is already on an issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Claim {
    Free,
    /// Someone claimed it a while ago and nothing followed.
    Stale,
    Taken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Size {
    Small,
    Medium,
    Large,
}

/// The reason to pick an issue. Each issue is shown in one lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Lane {
    QuickWin,
    Profile,
    DeepDive,
}

/// An issue that passed the filters, with everything needed to show it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub issue: Issue,
    pub project: Project,
    pub claim: Claim,
    pub size: Size,
    pub lane: Lane,
    pub score: i32,
    /// Kept apart from the saved list, and added when it is read.
    #[serde(skip)]
    pub review: Option<Review>,
}

impl Size {
    pub fn name(self) -> &'static str {
        match self {
            Size::Small => "small",
            Size::Medium => "medium",
            Size::Large => "large",
        }
    }
}

impl Lane {
    pub const ALL: [Lane; 3] = [Lane::QuickWin, Lane::Profile, Lane::DeepDive];

    pub fn name(self) -> &'static str {
        match self {
            Lane::QuickWin => "Quick wins",
            Lane::Profile => "Profile",
            Lane::DeepDive => "Deep dives",
        }
    }
}

impl Claim {
    pub fn name(self) -> &'static str {
        match self {
            Claim::Free => "unclaimed",
            Claim::Stale => "possibly stale claim",
            Claim::Taken => "taken",
        }
    }
}

impl Candidate {
    /// `None` when the issue is taken, or is not something to write code for.
    pub fn new(issue: Issue, project: Project, now: DateTime<Utc>) -> Option<Self> {
        let candidate = Self::chosen(issue, project, now);
        let is_wanted = candidate.claim != Claim::Taken && is_actionable(&candidate.issue);
        is_wanted.then_some(candidate)
    }

    /// An issue you picked yourself, so nothing rules it out.
    pub fn chosen(issue: Issue, project: Project, now: DateTime<Utc>) -> Self {
        let claim = claim(&issue, now);
        let size = guess_size(&issue);
        Self {
            claim,
            size,
            lane: lane(size, &project),
            score: score(&issue, &project, claim, now),
            issue,
            project,
            review: None,
        }
    }

    /// Replaces our guesses with what Claude found.
    pub fn apply_review(&mut self, review: Review) {
        self.size = review.size;
        self.lane = lane(review.size, &self.project);
        self.score += (i32::from(review.clarity) - 3) * 8;
        self.review = Some(review);
    }
}

/// Phrases people use when they take an issue.
const CLAIM_PHRASES: [&str; 19] = [
    "/assign",
    ".take",
    "assign me",
    "assign this to me",
    "assign it to me",
    "i'm working on",
    "i am working on",
    "i'll work on",
    "i will work on",
    "i'd like to work on",
    "i would like to work on",
    "i want to work on",
    "can i work on",
    "i'll take this",
    "i can take this",
    "can i take this",
    "i'll open a pr",
    "i'll submit a pr",
    "opened a pr",
];

const CLAIM_LASTS_DAYS: i64 = 30;

pub fn claim(issue: &Issue, now: DateTime<Utc>) -> Claim {
    if issue.assigned || issue.has_open_pr {
        return Claim::Taken;
    }
    match issue.comments.iter().rfind(|comment| is_claim(comment)) {
        Some(comment) if now - comment.created_at < Duration::days(CLAIM_LASTS_DAYS) => {
            Claim::Taken
        }
        Some(_) => Claim::Stale,
        None => Claim::Free,
    }
}

fn is_claim(comment: &Comment) -> bool {
    if comment.is_bot {
        return false;
    }
    // Skip quoted lines, so replying to a claim does not count as one.
    comment.body.lines().filter(|line| !line.trim_start().starts_with('>')).any(|line| {
        let line = line.to_lowercase().replace('’', "'");
        CLAIM_PHRASES.iter().any(|phrase| line.contains(phrase))
    })
}

/// Questions, empty reports and blocked work are not worth suggesting.
fn is_actionable(issue: &Issue) -> bool {
    let title = issue.title.to_lowercase();
    // What is left after a prefix such as `[Bug]:`.
    let subject = title.rsplit(']').next().unwrap_or_default().trim_matches([':', ' ']);
    let says_little = subject.chars().count() < 6;
    let asks = ["how ", "why ", "question", "help ", "discussion"]
        .iter()
        .any(|word| subject.starts_with(word));
    let is_scan_dump = title.contains("scan findings");
    if says_little || asks || is_scan_dump {
        return false;
    }

    !issue.has_label(&[
        "question",
        "discussion",
        "wontfix",
        "won't fix",
        "duplicate",
        "invalid",
        "blocked",
        "stale",
        "spam",
        "needs-info",
        "needs info",
        "needs repro",
        "needs-repro",
        "not planned",
    ])
}

fn guess_size(issue: &Issue) -> Size {
    const TASKS_IN_LARGE_ISSUE: usize = 4;
    let tasks = issue.body.matches("- [ ]").count();

    if issue.has_label(&["epic", "rfc", "proposal", "roadmap", "tracking"])
        || tasks >= TASKS_IN_LARGE_ISSUE
    {
        Size::Large
    } else if issue.has_label(&["good first", "good-first", "easy", "starter", "beginner", "typo"])
        || issue.has_label(&["documentation", "docs"])
    {
        Size::Small
    } else if issue.has_label(&["feature", "enhancement"]) {
        Size::Large
    } else {
        Size::Medium
    }
}

const WELL_KNOWN_STARS: u32 = 20_000;

pub fn lane(size: Size, project: &Project) -> Lane {
    const ONE_WEEK_HOURS: u32 = 7 * 24;
    let merges_fast = project.merge_rate().is_some_and(|rate| rate >= 0.4)
        && project.median_merge_hours.is_some_and(|hours| hours <= ONE_WEEK_HOURS);

    match size {
        Size::Large => Lane::DeepDive,
        Size::Small if merges_fast => Lane::QuickWin,
        _ if project.stars >= WELL_KNOWN_STARS => Lane::Profile,
        Size::Small => Lane::QuickWin,
        Size::Medium => Lane::DeepDive,
    }
}

/// Higher is better. The project's language plays no part on purpose.
fn score(issue: &Issue, project: &Project, claim: Claim, now: DateTime<Utc>) -> i32 {
    // Up to 40 points. The extra 2 and 5 keep "3 of 3 merged" from beating
    // "40 of 45 merged".
    let merge_points = (project.outside_merged + 2) * 40 / (project.outside_closed + 5);

    let body = issue.body.to_lowercase();
    let explains_itself =
        ["reproduc", "expected", "```", "steps to"].iter().any(|sign| body.contains(sign));
    let too_short = issue.body.trim().len() < 40;

    let mut score = merge_points as i32;
    score += if explains_itself { 15 } else { 0 };
    score -= if too_short { 20 } else { 0 };
    score += if issue.has_label(&["good first", "good-first", "help wanted", "help-wanted"]) {
        15
    } else {
        0
    };
    score += match (now - issue.created_at).num_days() {
        ..=30 => 10,
        31..=180 => 5,
        181..=365 => 0,
        _ => -10,
    };
    // Long threads usually mean disagreement or a hard problem.
    score -= if issue.comment_count > 15 { 10 } else { 0 };
    score -= if claim == Claim::Stale { 10 } else { 0 };
    score
}

/// Whether a project merges outside work often enough to be worth your time.
/// Projects with too little history get the benefit of the doubt.
pub fn is_welcoming(project: &Project) -> bool {
    const LOWEST_RATE: f64 = 0.15;
    !project.archived && project.merge_rate().is_none_or(|rate| rate >= LOWEST_RATE)
}

/// The best candidates of each lane, without letting one project fill the list.
pub fn pick(mut candidates: Vec<Candidate>, per_lane: usize, per_project: usize) -> Vec<Candidate> {
    candidates
        .sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.issue.key().cmp(&b.issue.key())));
    let mut shown: HashMap<String, usize> = HashMap::new();
    candidates.retain(|candidate| {
        let count = shown.entry(candidate.issue.repo.clone()).or_default();
        *count += 1;
        *count <= per_project
    });
    let mut in_lane: HashMap<Lane, usize> = HashMap::new();
    candidates.retain(|candidate| {
        let count = in_lane.entry(candidate.lane).or_default();
        *count += 1;
        *count <= per_lane
    });
    candidates
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::issues::samples::{issue, now, project};

    fn comment(body: &str, days_ago: i64) -> Comment {
        Comment {
            author: "someone".into(),
            is_bot: false,
            body: body.into(),
            created_at: now() - Duration::days(days_ago),
        }
    }

    fn claim_after(comment: Comment) -> Claim {
        let mut issue = issue("a/b", 1);
        issue.comments = vec![comment];
        claim(&issue, now())
    }

    #[test]
    fn claims_are_found_in_comments() {
        assert_eq!(claim_after(comment("Hi, I’m working on this!", 2)), Claim::Taken);
        assert_eq!(claim_after(comment("/assign", 2)), Claim::Taken);
        assert_eq!(claim_after(comment("I'm working on this", 90)), Claim::Stale);
        assert_eq!(claim_after(comment("Same problem here", 2)), Claim::Free);
        assert_eq!(claim_after(comment("Is anyone working on this?", 2)), Claim::Free);
    }

    #[test]
    fn quotes_and_bots_do_not_claim() {
        assert_eq!(claim_after(comment("> I'm working on this\nAny news?", 2)), Claim::Free);

        let mut bot = comment("Comment /assign to take this issue", 2);
        bot.is_bot = true;
        assert_eq!(claim_after(bot), Claim::Free);
    }

    #[test]
    fn assigned_issues_and_open_pull_requests_are_taken() {
        let mut assigned = issue("a/b", 1);
        assigned.assigned = true;
        assert!(Candidate::new(assigned, project("a/b"), now()).is_none());

        let mut has_pr = issue("a/b", 2);
        has_pr.has_open_pr = true;
        assert!(Candidate::new(has_pr, project("a/b"), now()).is_none());
    }

    #[test]
    fn questions_and_empty_reports_are_not_suggested() {
        let mut question = issue("a/b", 1);
        question.labels = vec!["Question".into()];
        assert!(Candidate::new(question, project("a/b"), now()).is_none());

        for title in ["How can I change the port?", "[BUG]", "[Security] Scan findings: 65 high"] {
            let mut issue = issue("a/b", 1);
            issue.title = title.into();
            assert!(Candidate::new(issue, project("a/b"), now()).is_none(), "{title}");
        }
    }

    #[test]
    fn language_has_no_effect_on_ranking() {
        let candidate = |language: Option<&str>| {
            let mut project = project("a/b");
            project.language = language.map(String::from);
            let found = Candidate::new(issue("a/b", 1), project, now()).unwrap();
            (found.score, found.lane)
        };
        assert_eq!(candidate(Some("Rust")), candidate(Some("COBOL")));
        assert_eq!(candidate(Some("Rust")), candidate(None));
    }

    #[test]
    fn lanes_follow_size_and_project() {
        let fast = project("a/fast");
        let mut famous = project("a/famous");
        famous.stars = 50_000;
        let mut slow = project("a/slow");
        slow.median_merge_hours = Some(2_000);

        assert_eq!(lane(Size::Small, &fast), Lane::QuickWin);
        assert_eq!(lane(Size::Medium, &famous), Lane::Profile);
        assert_eq!(lane(Size::Medium, &slow), Lane::DeepDive);
        assert_eq!(lane(Size::Large, &famous), Lane::DeepDive);
    }

    #[test]
    fn a_review_moves_an_issue_to_the_right_lane() {
        let mut candidate = Candidate::new(issue("a/b", 1), project("a/b"), now()).unwrap();
        assert_eq!(candidate.lane, Lane::DeepDive);
        let score = candidate.score;

        candidate.apply_review(crate::ai::samples::review(Size::Small));

        assert_eq!(candidate.lane, Lane::QuickWin);
        assert!(candidate.score > score, "clear issues move up");
    }

    #[test]
    fn projects_that_rarely_merge_are_unwelcoming() {
        let mut project = project("a/b");
        assert!(is_welcoming(&project));

        project.outside_merged = 1;
        assert!(!is_welcoming(&project));

        project.outside_closed = 2;
        assert!(is_welcoming(&project), "too little history to judge");
    }

    #[test]
    fn one_project_cannot_fill_the_list() {
        let candidates = (1..=5)
            .map(|number| ("a/busy", number))
            .chain([("a/quiet", 1)])
            .filter_map(|(repo, number)| Candidate::new(issue(repo, number), project(repo), now()))
            .collect();

        let picked = pick(candidates, 10, 2);

        let keys: Vec<String> = picked.iter().map(|c| c.issue.key()).collect();
        assert_eq!(keys, ["a/busy#1", "a/busy#2", "a/quiet#1"]);
    }
}
