//! Gathers issues from many projects at once.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::github;
use crate::rank::{self, Candidate};
use crate::search::{self, Search};
use crate::store::{Feed, Store};

/// How many projects are read at the same time.
const WORKERS: usize = 8;
const PROJECTS_PER_SEARCH: usize = 40;
const ISSUES_PER_LANE: usize = 12;
const ISSUES_PER_PROJECT: usize = 3;

/// What came back, and how many projects could not be read.
pub struct Found {
    pub candidates: Vec<Candidate>,
    pub failed: usize,
}

/// Finds issues that match a search. `progress` hears how many projects are
/// done, out of how many.
pub fn find(
    search: &Search,
    config: &Config,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Result<Found> {
    let mut projects = Vec::new();
    for query in search.queries(config.min_stars, Utc::now()) {
        projects = github::search_projects(&query, "stars", PROJECTS_PER_SEARCH)?;
        if !projects.is_empty() {
            break;
        }
    }
    let mut found = read_projects(&projects, search.label.as_deref(), config, progress)?;
    if let Some(size) = search.size {
        found.candidates.retain(|candidate| candidate.size == size);
    }
    found.candidates = rank::pick(found.candidates, ISSUES_PER_LANE, ISSUES_PER_PROJECT);
    Ok(found)
}

/// The projects "For you" looks at, kept for a week.
#[derive(Serialize, Deserialize)]
struct Pool {
    found_at: DateTime<Utc>,
    topics: Vec<String>,
    projects: Vec<String>,
}

/// A finished refresh, and how many projects could not be read.
pub struct Refreshed {
    pub feed: Feed,
    pub failed: usize,
}

/// Builds the "For you" list. The caller saves it.
pub fn refresh(
    store: &Store,
    config: &Config,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Result<Refreshed> {
    let mut projects = project_pool(store, config)?;
    for pin in &config.pins {
        if !contains(&projects, pin) {
            projects.push(pin.clone());
        }
    }
    let mut found = read_projects(&projects, None, config, progress)?;
    // Projects without a language are usually lists of links.
    found.candidates.retain(|candidate| candidate.project.language.is_some());
    let candidates = rank::pick(found.candidates, ISSUES_PER_LANE, ISSUES_PER_PROJECT);
    Ok(Refreshed { feed: Feed { fetched_at: Utc::now(), candidates }, failed: found.failed })
}

fn project_pool(store: &Store, config: &Config) -> Result<Vec<String>> {
    const SETTING: &str = "pool";
    const PROJECTS_PER_TOPIC: usize = 10;

    let now = Utc::now();
    let saved: Option<Pool> =
        store.setting(SETTING)?.and_then(|text| serde_json::from_str(&text).ok());
    if let Some(pool) = saved
        && pool.topics == config.topics
        && now - pool.found_at < Duration::days(7)
    {
        return Ok(pool.projects);
    }

    let mut projects = Vec::new();
    for topic in &config.topics {
        let query = format!("{} topic:{topic}", search::active_projects(config.min_stars, now));
        // The biggest projects, and the ones asking for help the most.
        for sort in ["stars", "help-wanted-issues"] {
            for name in github::search_projects(&query, sort, PROJECTS_PER_TOPIC)? {
                if !contains(&projects, &name) {
                    projects.push(name);
                }
            }
        }
    }
    let pool = Pool { found_at: now, topics: config.topics.clone(), projects };
    store.set_setting(SETTING, &serde_json::to_string(&pool)?)?;
    Ok(pool.projects)
}

/// GitHub names ignore upper and lower case.
fn contains(names: &[String], name: &str) -> bool {
    names.iter().any(|other| other.eq_ignore_ascii_case(name))
}

/// Reads projects in parallel. One that cannot be read is counted and
/// skipped; it is an error only when none could be read.
fn read_projects(
    projects: &[String],
    label: Option<&str>,
    config: &Config,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Result<Found> {
    let projects: Vec<&String> =
        projects.iter().filter(|name| !contains(&config.blocks, name)).collect();
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let results = Mutex::new(Vec::new());

    // Each worker takes the next unread project until none are left.
    thread::scope(|scope| {
        for _ in 0..WORKERS.min(projects.len()) {
            scope.spawn(|| {
                while let Some(name) = projects.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let result = read_project(name, label, contains(&config.pins, name));
                    if let Ok(mut results) = results.lock() {
                        results.push(result);
                    }
                    progress(done.fetch_add(1, Ordering::Relaxed) + 1, projects.len());
                }
            });
        }
    });

    let results = results.into_inner().ok().context("a worker stopped unexpectedly")?;
    let mut found = Found { candidates: Vec::new(), failed: 0 };
    let mut last_error = None;
    for result in results {
        match result {
            Ok(candidates) => found.candidates.extend(candidates),
            Err(error) => {
                found.failed += 1;
                last_error = Some(error);
            }
        }
    }
    match last_error {
        Some(error) if found.failed == projects.len() => Err(error),
        _ => Ok(found),
    }
}

/// Issues are the slow part, so they are only read for welcoming projects.
fn read_project(name: &str, label: Option<&str>, pinned: bool) -> Result<Vec<Candidate>> {
    let project = github::project(name)?;
    if !pinned && !rank::is_welcoming(&project) {
        return Ok(Vec::new());
    }
    let now = Utc::now();
    Ok(github::issues(&project.name, label)?
        .into_iter()
        .filter_map(|issue| Candidate::new(issue, project.clone(), now))
        .collect())
}
