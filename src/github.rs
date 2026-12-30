//! Talks to GitHub through the `gh` command, which already has your login.

use std::collections::HashMap;
use std::process::Command;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::issues::{Comment, Issue, Project};
use crate::process;
use crate::pull::Draft;
use crate::track::{Pull, PullState, Remark, Snapshot, Verdict, Work};

const PROJECT_QUERY: &str = "
query($owner: String!, $name: String!) {
  repository(owner: $owner, name: $name) {
    nameWithOwner description stargazerCount isArchived
    primaryLanguage { name }
    pullRequests(first: 50, states: [MERGED, CLOSED], orderBy: {field: UPDATED_AT, direction: DESC}) {
      nodes { createdAt mergedAt authorAssociation author { __typename login } }
    }
  }
}";

const ISSUES_QUERY: &str = "
query($owner: String!, $name: String!, $labels: [String!]) {
  repository(owner: $owner, name: $name) {
    issues(first: 40, states: OPEN, labels: $labels, orderBy: {field: UPDATED_AT, direction: DESC}) {
      nodes { ...Details }
    }
  }
}";

const ISSUE_QUERY: &str = "
query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) { issue(number: $number) { ...Details } }
}";

/// The part both issue queries share.
const ISSUE_DETAILS: &str = "
fragment Details on Issue {
  number title url body state createdAt updatedAt
  labels(first: 15) { nodes { name } }
  assignees(first: 1) { totalCount }
  comments(last: 15) { totalCount nodes { body createdAt author { __typename login } } }
  closedByPullRequestsReferences(first: 5, includeClosedPrs: false) { nodes { state } }
  timelineItems(last: 20, itemTypes: [CROSS_REFERENCED_EVENT]) {
    nodes {
      ... on CrossReferencedEvent {
        source { ... on PullRequest { state repository { nameWithOwner } } }
      }
    }
  }
}";

const SNAPSHOT_QUERY: &str = "
query($owner: String!, $name: String!, $number: Int!, $branch: String!, $hasBranch: Boolean!) {
  repository(owner: $owner, name: $name) {
    issue(number: $number) {
      state
      closedByPullRequestsReferences(first: 10, includeClosedPrs: true) {
        nodes { repository { nameWithOwner } ...Pull }
      }
      comments(last: 20) { nodes { ...Remark } }
      timelineItems(last: 30, itemTypes: [CROSS_REFERENCED_EVENT]) {
        nodes {
          ... on CrossReferencedEvent {
            source {
              ... on PullRequest { number state author { __typename login } repository { nameWithOwner } }
            }
          }
        }
      }
    }
    pullRequests(headRefName: $branch, first: 10, orderBy: {field: CREATED_AT, direction: DESC})
      @include(if: $hasBranch) { nodes { ...Pull } }
  }
}
fragment Pull on PullRequest {
  number state url headRefOid mergeable
  author { __typename login }
  comments(last: 20) { nodes { ...Remark } }
  reviews(last: 20) {
    nodes { id url body state submittedAt authorAssociation author { __typename login } }
  }
  reviewThreads(last: 30) {
    nodes {
      isResolved path line
      comments(last: 10) {
        nodes { id url body createdAt authorAssociation author { __typename login } }
      }
    }
  }
  commits(last: 1) {
    nodes {
      commit {
        committedDate
        statusCheckRollup {
          state
          contexts(first: 100) {
            nodes {
              ... on CheckRun { name conclusion detailsUrl }
              ... on StatusContext { context state targetUrl }
            }
          }
        }
      }
    }
  }
}
fragment Remark on IssueComment {
  id url body createdAt authorAssociation author { __typename login }
}";

/// Names of projects matching a search, best first by `sort`.
pub fn search_projects(query: &str, sort: &str, limit: usize) -> Result<Vec<String>> {
    let query = format!("q={query}");
    let sort = format!("sort={sort}");
    let limit = format!("per_page={limit}");
    let arguments =
        ["api", "-X", "GET", "search/repositories", "-f", &query, "-f", &sort, "-f", &limit];
    let reply: SearchReply = serde_json::from_str(&with_retries(|| gh(&arguments, None))?)
        .context("GitHub sent an unexpected reply")?;
    Ok(reply.items.into_iter().map(|item| item.full_name).collect())
}

/// Reads a project and how it treats outside pull requests.
pub fn project(repo: &str) -> Result<Project> {
    let data: RepositoryData<RawProject> = graphql(PROJECT_QUERY, repo_variables(repo)?)?;
    let raw = data.repository.with_context(|| format!("{repo} was not found"))?;
    Ok(raw.into())
}

/// Reads the most recently active open issues, optionally with one label.
pub fn issues(repo: &str, label: Option<&str>) -> Result<Vec<Issue>> {
    let mut variables = repo_variables(repo)?;
    if let Some(label) = label {
        // Projects write `good first issue` and `good-first-issue`; ask for both.
        variables["labels"] = json!([label, label.replace('-', " ")]);
    }
    let data: RepositoryData<RawIssues> =
        graphql(&format!("{ISSUES_QUERY}{ISSUE_DETAILS}"), variables)?;
    let raw = data.repository.with_context(|| format!("{repo} was not found"))?;
    Ok(raw.issues.nodes.into_iter().map(|issue| issue.into_issue(repo)).collect())
}

/// Reads one issue as it is right now. An issue that was closed is an error.
pub fn issue(repo: &str, number: u32) -> Result<Issue> {
    let mut variables = repo_variables(repo)?;
    variables["number"] = json!(number);
    let data: RepositoryData<RawOneIssue> =
        graphql(&format!("{ISSUE_QUERY}{ISSUE_DETAILS}"), variables)?;
    let issue = data
        .repository
        .and_then(|repository| repository.issue)
        .with_context(|| format!("{repo}#{number} was not found"))?;
    if issue.state != "OPEN" {
        bail!("{repo}#{number} has been closed");
    }
    Ok(issue.into_issue(repo))
}

/// Reads what happened to a started issue and its pull request.
pub fn snapshot(work: &Work, me: &str) -> Result<Snapshot> {
    let issue = &work.candidate.issue;
    let mut variables = repo_variables(&issue.repo)?;
    variables["number"] = json!(issue.number);
    variables["branch"] = json!(work.branch);
    variables["hasBranch"] = json!(work.is_set_up());
    let data: RepositoryData<RawSnapshot> = graphql(SNAPSHOT_QUERY, variables)?;
    let raw = data.repository.with_context(|| format!("{} was not found", issue.repo))?;
    Ok(raw.into_snapshot(&issue.repo, me))
}

/// The account `gh` is logged in to.
#[derive(Debug, Deserialize)]
pub struct Account {
    pub login: String,
    pub id: u64,
}

pub fn me() -> Result<Account> {
    let text = with_retries(|| gh(&["api", "user"], None))?;
    serde_json::from_str(&text).context("GitHub sent an unexpected reply")
}

/// Forks a project into your account and returns the fork's name. An
/// existing fork is reused, and your own project needs none.
pub fn fork(repo: &str, me: &Account) -> Result<String> {
    if repo.split('/').next().is_some_and(|owner| owner.eq_ignore_ascii_case(&me.login)) {
        return Ok(repo.to_string());
    }
    let path = format!("repos/{repo}/forks");
    let text = gh(&["api", "-X", "POST", &path, "-F", "default_branch_only=true"], None)?;
    let fork: SearchItem =
        serde_json::from_str(&text).context("GitHub sent an unexpected reply")?;
    Ok(fork.full_name)
}

/// Opens a pull request against the project's main branch. Never repeated
/// automatically, so a slow reply cannot open two.
pub fn create_pull(repo: &str, head: &str, draft: &Draft) -> Result<u32> {
    #[derive(Deserialize)]
    struct About {
        default_branch: String,
    }
    #[derive(Deserialize)]
    struct Created {
        number: u32,
    }
    let about: About =
        serde_json::from_str(&with_retries(|| gh(&["api", &format!("repos/{repo}")], None))?)
            .context("GitHub sent an unexpected reply")?;
    let request = json!({
        "title": draft.title, "body": draft.body, "head": head, "base": about.default_branch,
    });
    let path = format!("repos/{repo}/pulls");
    let text = gh(&["api", "-X", "POST", &path, "--input", "-"], Some(&request.to_string()))?;
    let created: Created =
        serde_json::from_str(&text).context("GitHub sent an unexpected reply")?;
    Ok(created.number)
}

fn repo_variables(repo: &str) -> Result<Value> {
    let (owner, name) =
        repo.split_once('/').with_context(|| format!("{repo:?} should look like owner/name"))?;
    Ok(json!({ "owner": owner, "name": name }))
}

fn graphql<T: DeserializeOwned>(query: &str, variables: Value) -> Result<T> {
    let request = json!({ "query": query, "variables": variables }).to_string();
    let text = with_retries(|| gh(&["api", "graphql", "--input", "-"], Some(&request)))?;
    let response: Response<T> =
        serde_json::from_str(&text).context("GitHub sent an unexpected reply")?;
    Ok(response.data)
}

/// Tries again when GitHub has a temporary problem.
fn with_retries(request: impl Fn() -> Result<String>) -> Result<String> {
    let mut attempt = 0;
    loop {
        attempt += 1;
        match request() {
            Ok(text) => return Ok(text),
            Err(error) if attempt < 3 && is_temporary(&error.to_string()) => {
                thread::sleep(Duration::from_secs(2 * attempt));
            }
            Err(error) => return Err(error),
        }
    }
}

fn is_temporary(message: &str) -> bool {
    let message = message.to_lowercase();
    ["502", "503", "504", "timeout", "timed out", "connection reset", "secondary rate limit"]
        .iter()
        .any(|sign| message.contains(sign))
}

/// Runs `gh` and returns what it printed.
fn gh(arguments: &[&str], input: Option<&str>) -> Result<String> {
    let mut command = Command::new("gh");
    command.args(arguments).env("GH_PROMPT_DISABLED", "1");
    let output = process::run(&mut command, input)?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        let message = message.trim();
        if message.contains("gh auth login") {
            bail!("gh is not logged in; run `gh auth login`");
        }
        bail!("GitHub request failed: {}", clean(message));
    }
    String::from_utf8(output.stdout).context("gh sent text that is not UTF-8")
}

/// Removes control characters, so text from GitHub cannot send commands to
/// your terminal. Line breaks and tabs become spaces.
pub fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string()
}

/// Like `clean`, but keeps line breaks and limits the length.
fn clean_body(text: &str) -> String {
    const LONGEST_BODY: usize = 6_000;
    text.chars().filter(|c| *c == '\n' || !c.is_control()).take(LONGEST_BODY).collect()
}

// GitHub's reply, in the shape it is sent.

#[derive(Deserialize)]
struct Response<T> {
    data: T,
}

#[derive(Deserialize)]
struct SearchReply {
    items: Vec<SearchItem>,
}

#[derive(Deserialize)]
struct SearchItem {
    full_name: String,
}

#[derive(Deserialize)]
struct RepositoryData<T> {
    repository: Option<T>,
}

#[derive(Deserialize)]
struct List<T> {
    nodes: Vec<T>,
}

#[derive(Deserialize)]
struct Name {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Total {
    total_count: u32,
}

/// `None` in the places this is used means the account was deleted.
#[derive(Deserialize)]
struct RawAuthor {
    #[serde(rename = "__typename")]
    kind: String,
    login: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawProject {
    name_with_owner: String,
    description: Option<String>,
    stargazer_count: u32,
    is_archived: bool,
    primary_language: Option<Name>,
    pull_requests: List<RawPull>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPull {
    created_at: DateTime<Utc>,
    merged_at: Option<DateTime<Utc>>,
    author_association: String,
    author: Option<RawAuthor>,
}

#[derive(Deserialize)]
struct RawOneIssue {
    issue: Option<RawIssue>,
}

#[derive(Deserialize)]
struct RawIssues {
    issues: List<RawIssue>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawIssue {
    number: u32,
    title: String,
    url: String,
    body: String,
    state: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    labels: Option<List<Name>>,
    assignees: Total,
    comments: RawComments,
    closed_by_pull_requests_references: Option<List<RawState>>,
    timeline_items: List<RawEvent>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawComments {
    total_count: u32,
    nodes: Vec<RawComment>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawComment {
    body: String,
    created_at: DateTime<Utc>,
    author: Option<RawAuthor>,
}

#[derive(Deserialize)]
struct RawState {
    state: String,
}

#[derive(Deserialize)]
struct RawEvent {
    source: Option<RawSource>,
}

/// Empty when the issue was mentioned by another issue, not a pull request.
#[derive(Deserialize)]
struct RawSource {
    state: Option<String>,
    repository: Option<RawRepositoryName>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawRepositoryName {
    name_with_owner: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSnapshot {
    issue: Option<RawWatchedIssue>,
    /// Missing when the issue has no branch yet.
    pull_requests: Option<List<RawWatchedPull>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawWatchedIssue {
    state: String,
    comments: List<RawRemark>,
    timeline_items: List<RawMention>,
    closed_by_pull_requests_references: List<RawWatchedPull>,
}

#[derive(Deserialize)]
struct RawMention {
    source: Option<RawMentioningPull>,
}

/// Empty when the mention is not in a pull request.
#[derive(Deserialize)]
struct RawMentioningPull {
    number: Option<u32>,
    state: Option<String>,
    author: Option<RawAuthor>,
    repository: Option<RawRepositoryName>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawWatchedPull {
    /// Asked for only where another project's pull request could show up.
    repository: Option<RawRepositoryName>,
    number: u32,
    state: String,
    url: String,
    head_ref_oid: String,
    mergeable: String,
    author: Option<RawAuthor>,
    comments: List<RawRemark>,
    reviews: List<RawReview>,
    review_threads: List<RawThread>,
    commits: List<RawCommit>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawThread {
    is_resolved: bool,
    path: String,
    /// Missing when the line is gone.
    line: Option<u32>,
    comments: List<RawRemark>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawRemark {
    id: String,
    url: String,
    body: String,
    created_at: DateTime<Utc>,
    author_association: String,
    author: Option<RawAuthor>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawReview {
    id: String,
    url: String,
    body: String,
    state: String,
    /// Missing while the reviewer is still writing.
    submitted_at: Option<DateTime<Utc>>,
    author_association: String,
    author: Option<RawAuthor>,
}

#[derive(Deserialize)]
struct RawCommit {
    commit: RawChecks,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawChecks {
    committed_date: DateTime<Utc>,
    status_check_rollup: Option<RawRollup>,
}

#[derive(Deserialize)]
struct RawRollup {
    state: String,
    contexts: List<RawCheck>,
}

/// GitHub has two kinds of checks, with different names for the same things.
#[derive(Deserialize)]
struct RawCheck {
    #[serde(alias = "context")]
    name: String,
    /// Missing while the check is running.
    #[serde(alias = "state")]
    conclusion: Option<String>,
    #[serde(rename = "detailsUrl", alias = "targetUrl")]
    url: Option<String>,
}

impl RawRollup {
    /// Names and links of the checks that failed.
    fn failed(self, pull_url: &str) -> Vec<(String, String)> {
        let all_checks = format!("{pull_url}/checks");
        let mut failed: Vec<_> = self
            .contexts
            .nodes
            .into_iter()
            .filter(|check| {
                matches!(
                    check.conclusion.as_deref(),
                    Some("FAILURE" | "ERROR" | "TIMED_OUT" | "STARTUP_FAILURE")
                )
            })
            .map(|check| (clean(&check.name), check.url.unwrap_or_else(|| all_checks.clone())))
            .collect();
        // Some projects have more checks than fit in one reply.
        if failed.is_empty() && matches!(self.state.as_str(), "FAILURE" | "ERROR") {
            failed.push((String::from("a check"), all_checks));
        }
        failed
    }
}

impl RawSnapshot {
    fn into_snapshot(self, repo: &str, me: &str) -> Snapshot {
        let is_me = |author: &Option<RawAuthor>| author.as_ref().is_some_and(|a| a.login == me);
        let (issue_is_open, issue_comments, mentions, linked) = match self.issue {
            Some(issue) => (
                issue.state == "OPEN",
                issue.comments.nodes,
                issue.timeline_items.nodes,
                issue.closed_by_pull_requests_references.nodes,
            ),
            None => (false, Vec::new(), Vec::new(), Vec::new()),
        };
        // The branch finds a pull request that forgot to mention the issue;
        // the link finds one that was made outside quarry.
        let from_branch = self.pull_requests.map(|pulls| pulls.nodes).unwrap_or_default();
        let linked = linked
            .into_iter()
            .rev()
            .filter(|pull| pull.repository.as_ref().is_some_and(|r| r.name_with_owner == repo));
        let rivals = mentions
            .into_iter()
            .filter_map(|mention| mention.source)
            .filter(|pull| {
                pull.state.as_deref() == Some("OPEN")
                    && pull.repository.as_ref().is_some_and(|r| r.name_with_owner == repo)
                    && !is_me(&pull.author)
            })
            .filter_map(|pull| Some((pull.number?, pull.author?.login)))
            .collect();

        Snapshot {
            issue_is_open,
            issue_comments: issue_comments.into_iter().map(RawRemark::into_remark).collect(),
            // Others may use the same branch name in their own forks.
            pull: from_branch
                .into_iter()
                .chain(linked)
                .find(|pull| is_me(&pull.author))
                .map(RawWatchedPull::into_pull),
            rivals,
        }
    }
}

impl RawWatchedPull {
    fn into_pull(self) -> Pull {
        let commit = self.commits.nodes.into_iter().next().map(|node| node.commit);
        let pushed_at = commit.as_ref().map(|commit| commit.committed_date).unwrap_or_default();
        let checks = commit.and_then(|commit| commit.status_check_rollup);
        let threads = self.review_threads.nodes.into_iter().flat_map(|thread| {
            let line = thread.line.map(|line| format!(":{line}")).unwrap_or_default();
            let place = clean(&format!("{}{line}", thread.path));
            thread.comments.nodes.into_iter().map(move |comment| Remark {
                place: Some(place.clone()),
                is_resolved: thread.is_resolved,
                ..comment.into_remark()
            })
        });
        Pull {
            number: self.number,
            state: match self.state.as_str() {
                "OPEN" => PullState::Open,
                "MERGED" => PullState::Merged,
                _ => PullState::Closed,
            },
            commit: self.head_ref_oid,
            pushed_at,
            failed_checks: checks.map(|checks| checks.failed(&self.url)).unwrap_or_default(),
            has_conflicts: self.mergeable == "CONFLICTING",
            threads: threads.collect(),
            comments: self.comments.nodes.into_iter().map(RawRemark::into_remark).collect(),
            reviews: self.reviews.nodes.into_iter().filter_map(RawReview::into_review).collect(),
        }
    }
}

impl RawRemark {
    fn into_remark(self) -> Remark {
        let said = (self.id, self.url, self.body);
        remark(said, self.author, &self.author_association, self.created_at)
    }
}

impl RawReview {
    fn into_review(self) -> Option<(Remark, Verdict)> {
        let verdict = match self.state.as_str() {
            "APPROVED" => Verdict::Approved,
            "CHANGES_REQUESTED" => Verdict::ChangesRequested,
            "COMMENTED" => Verdict::Commented,
            _ => return None,
        };
        let at = self.submitted_at?;
        let said = (self.id, self.url, self.body);
        Some((remark(said, self.author, &self.author_association, at), verdict))
    }
}

fn remark(
    (id, url, body): (String, String, String),
    author: Option<RawAuthor>,
    association: &str,
    at: DateTime<Utc>,
) -> Remark {
    let is_bot = author.as_ref().is_some_and(|author| author.kind == "Bot");
    Remark {
        id,
        author: author.map_or_else(|| String::from("someone"), |author| author.login),
        is_bot,
        is_maintainer: is_team(association),
        at,
        body: clean_body(&body),
        url,
        place: None,
        is_resolved: false,
    }
}

fn is_team(association: &str) -> bool {
    matches!(association, "OWNER" | "MEMBER" | "COLLABORATOR")
}

impl From<RawProject> for Project {
    fn from(raw: RawProject) -> Self {
        let outside = outside_pulls(&raw.pull_requests.nodes);
        let mut merge_hours: Vec<i64> = outside
            .iter()
            .filter_map(|pull| Some((pull.merged_at? - pull.created_at).num_hours()))
            .collect();
        merge_hours.sort_unstable();

        Project {
            name: raw.name_with_owner,
            description: clean(raw.description.as_deref().unwrap_or_default()),
            language: raw.primary_language.map(|language| language.name),
            stars: raw.stargazer_count,
            archived: raw.is_archived,
            outside_closed: outside.len() as u32,
            outside_merged: merge_hours.len() as u32,
            median_merge_hours: merge_hours
                .get(merge_hours.len() / 2)
                .and_then(|hours| u32::try_from(*hours).ok()),
        }
    }
}

/// Pull requests from people outside the core team.
///
/// GitHub only reports team members who made their membership public, so
/// anyone with many recent pull requests is treated as part of the team too.
fn outside_pulls(pulls: &[RawPull]) -> Vec<&RawPull> {
    const REGULAR: usize = 5;
    let mut per_author: HashMap<&str, usize> = HashMap::new();
    for author in pulls.iter().filter_map(|pull| pull.author.as_ref()) {
        *per_author.entry(author.login.as_str()).or_default() += 1;
    }
    pulls
        .iter()
        .filter(|pull| {
            let is_occasional_person = pull.author.as_ref().is_some_and(|author| {
                author.kind == "User" && per_author[author.login.as_str()] < REGULAR
            });
            !is_team(&pull.author_association) && is_occasional_person
        })
        .collect()
}

impl RawIssue {
    fn into_issue(self, repo: &str) -> Issue {
        let closing_pr = self
            .closed_by_pull_requests_references
            .is_some_and(|list| list.nodes.iter().any(|pull| pull.state == "OPEN"));
        // Mentions from other projects say nothing about who is fixing this one.
        let mentioned_by_open_pr =
            self.timeline_items.nodes.iter().filter_map(|event| event.source.as_ref()).any(
                |source| {
                    source.state.as_deref() == Some("OPEN")
                        && source.repository.as_ref().is_some_and(|r| r.name_with_owner == repo)
                },
            );

        Issue {
            repo: repo.to_string(),
            number: self.number,
            title: clean(&self.title),
            url: self.url,
            body: clean_body(&self.body),
            labels: self
                .labels
                .map(|list| list.nodes.iter().map(|label| clean(&label.name)).collect())
                .unwrap_or_default(),
            created_at: self.created_at,
            updated_at: self.updated_at,
            assigned: self.assignees.total_count > 0,
            has_open_pr: closing_pr || mentioned_by_open_pr,
            comment_count: self.comments.total_count,
            comments: self.comments.nodes.into_iter().map(Comment::from).collect(),
        }
    }
}

impl From<RawComment> for Comment {
    fn from(raw: RawComment) -> Self {
        let (author, is_bot) = match raw.author {
            Some(author) => (author.login, author.kind == "Bot"),
            None => (String::from("ghost"), false),
        };
        Comment { author, is_bot, body: clean_body(&raw.body), created_at: raw.created_at }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pull(login: &str, association: &str, merged: bool) -> Value {
        json!({
            "createdAt": "2026-12-01T00:00:00Z",
            "mergedAt": merged.then_some("2026-12-02T00:00:00Z"),
            "authorAssociation": association,
            "author": { "__typename": "User", "login": login },
        })
    }

    fn project_with(pulls: Vec<Value>) -> Project {
        let raw: RawProject = serde_json::from_value(json!({
            "nameWithOwner": "a/b", "description": null, "stargazerCount": 10,
            "isArchived": false, "primaryLanguage": null,
            "pullRequests": { "nodes": pulls },
        }))
        .unwrap();
        raw.into()
    }

    fn raw_issue(changes: Value) -> Issue {
        let mut issue = json!({
            "number": 1, "title": "Title", "url": "https://github.com/a/b/issues/1", "body": "", "state": "OPEN",
            "createdAt": "2026-12-01T00:00:00Z", "updatedAt": "2026-12-01T00:00:00Z",
            "labels": { "nodes": [{ "name": "bug" }] },
            "assignees": { "totalCount": 0 },
            "comments": { "totalCount": 0, "nodes": [] },
            "closedByPullRequestsReferences": { "nodes": [] },
            "timelineItems": { "nodes": [] },
        });
        for (key, value) in changes.as_object().unwrap() {
            issue[key] = value.clone();
        }
        serde_json::from_value::<RawIssue>(issue).unwrap().into_issue("a/b")
    }

    #[test]
    fn merge_history_counts_only_outsiders() {
        let mut pulls = vec![
            pull("ann", "CONTRIBUTOR", true),
            pull("bob", "NONE", false),
            pull("owner", "OWNER", true),
        ];
        // Looks like an outsider, but opens too many pull requests to be one.
        pulls.extend((0..5).map(|_| pull("hidden-member", "CONTRIBUTOR", true)));
        let mut bot = pull("dependabot", "NONE", true);
        bot["author"]["__typename"] = json!("Bot");
        pulls.push(bot);
        let mut deleted = pull("x", "NONE", true);
        deleted["author"] = Value::Null;
        pulls.push(deleted);

        let project = project_with(pulls);

        assert_eq!((project.outside_closed, project.outside_merged), (2, 1));
        assert_eq!(project.median_merge_hours, Some(24));
    }

    #[test]
    fn a_project_without_pull_requests_is_fine() {
        let project = project_with(vec![]);
        assert_eq!(project.median_merge_hours, None);
        assert_eq!(project.language_name(), "no language");
    }

    #[test]
    fn open_pull_requests_are_noticed() {
        let mention = |state: &str, repo: &str| {
            let source = json!({ "state": state, "repository": { "nameWithOwner": repo } });
            raw_issue(json!({ "timelineItems": { "nodes": [{ "source": source }] } }))
        };
        assert!(mention("OPEN", "a/b").has_open_pr);
        assert!(!mention("CLOSED", "a/b").has_open_pr);
        assert!(!mention("OPEN", "other/project").has_open_pr);

        let closing = json!({ "nodes": [{ "state": "OPEN" }] });
        assert!(raw_issue(json!({ "closedByPullRequestsReferences": closing })).has_open_pr);

        let another_issue = json!({ "nodes": [{ "source": {} }] });
        assert!(!raw_issue(json!({ "timelineItems": another_issue })).has_open_pr);
    }

    #[test]
    fn terminal_commands_are_removed_from_text() {
        let issue = raw_issue(json!({ "title": "Fix\u{1b}[2J this\nnow" }));
        assert_eq!(issue.title, "Fix[2J this now");
    }

    #[test]
    fn snapshots_find_your_pull_request_and_rivals() {
        let author = |login: &str| json!({ "__typename": "User", "login": login });
        let pull = |number: u32, login: &str| {
            json!({
                "number": number, "state": "OPEN", "headRefOid": "abc", "author": author(login),
                "url": "https://github.com/a/b/pull/8", "mergeable": "CONFLICTING",
                "comments": { "nodes": [] },
                "reviewThreads": { "nodes": [{
                    "isResolved": false, "path": "src/lib.rs", "line": 12,
                    "comments": { "nodes": [{
                        "id": "t1", "url": "https://github.com/a/b/pull/8#t1", "body": "Rename this",
                        "createdAt": "2026-12-01T00:00:00Z", "authorAssociation": "MEMBER",
                        "author": author("ann"),
                    }] },
                }] },
                "reviews": { "nodes": [
                    { "id": "r1", "url": "", "body": "", "state": "APPROVED", "submittedAt": "2026-12-01T00:00:00Z",
                      "authorAssociation": "MEMBER", "author": author("ann") },
                    { "id": "r2", "url": "", "body": "", "state": "PENDING", "submittedAt": null,
                      "authorAssociation": "MEMBER", "author": author("ann") },
                ] },
                "commits": { "nodes": [{ "commit": {
                    "committedDate": "2026-12-01T00:00:00Z",
                    "statusCheckRollup": { "state": "FAILURE", "contexts": { "nodes": [
                        { "name": "lint", "conclusion": "FAILURE", "detailsUrl": "https://ci.example/1" },
                        { "name": "slow", "conclusion": null, "detailsUrl": "https://ci.example/2" },
                        { "context": "cla", "state": "SUCCESS", "targetUrl": null },
                    ] } },
                } }] },
            })
        };
        let mention = |number: u32, login: &str| {
            json!({ "source": { "number": number, "state": "OPEN", "author": author(login),
                                "repository": { "nameWithOwner": "a/b" } } })
        };
        let raw: RawSnapshot = serde_json::from_value(json!({
            "issue": {
                "state": "OPEN", "comments": { "nodes": [] },
                "timelineItems": { "nodes": [mention(8, "me"), mention(9, "bob"), { "source": {} }] },
                "closedByPullRequestsReferences": { "nodes": [] },
            },
            "pullRequests": { "nodes": [pull(7, "stranger"), pull(8, "me")] },
        }))
        .unwrap();

        let snapshot = raw.into_snapshot("a/b", "me");

        assert_eq!(snapshot.rivals, [(9, "bob".to_string())]);
        let pull = snapshot.pull.unwrap();
        assert_eq!((pull.number, pull.has_conflicts, pull.reviews.len()), (8, true, 1));
        assert_eq!(pull.failed_checks, [("lint".to_string(), "https://ci.example/1".to_string())]);
        assert_eq!(pull.threads[0].place.as_deref(), Some("src/lib.rs:12"));
    }

    #[test]
    fn a_pull_request_made_elsewhere_is_found_by_its_link() {
        let author = json!({ "__typename": "User", "login": "me" });
        let pull = |number: u32, repo: &str| {
            json!({
                "repository": { "nameWithOwner": repo },
                "number": number, "state": "OPEN", "headRefOid": "abc", "author": author,
                "url": "", "mergeable": "UNKNOWN", "reviewThreads": { "nodes": [] },
                "comments": { "nodes": [] }, "reviews": { "nodes": [] }, "commits": { "nodes": [] },
            })
        };
        let raw: RawSnapshot = serde_json::from_value(json!({
            "issue": {
                "state": "OPEN", "comments": { "nodes": [] }, "timelineItems": { "nodes": [] },
                "closedByPullRequestsReferences": { "nodes": [pull(4, "a/b"), pull(5, "me/b")] },
            },
        }))
        .unwrap();

        assert_eq!(raw.into_snapshot("a/b", "me").pull.unwrap().number, 4);
    }

    #[test]
    fn only_temporary_problems_are_retried() {
        assert!(is_temporary("HTTP 502: Bad Gateway"));
        assert!(!is_temporary("HTTP 401: Bad credentials"));
    }
}
