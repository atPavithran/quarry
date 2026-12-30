//! Gathers issues from many projects at once.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use anyhow::{Context, Result};
use chrono::Utc;

use crate::github;
use crate::rank::{self, Candidate};
use crate::search::Search;

/// How many projects are read at the same time.
const WORKERS: usize = 8;
const PROJECTS_PER_SEARCH: usize = 40;
const ISSUES_SHOWN: usize = 30;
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
    min_stars: u32,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Result<Found> {
    let mut projects = Vec::new();
    for query in search.queries(min_stars, Utc::now()) {
        projects = github::search_projects(&query, "stars", PROJECTS_PER_SEARCH)?;
        if !projects.is_empty() {
            break;
        }
    }
    let mut found = read_projects(&projects, search.label.as_deref(), progress)?;
    if let Some(size) = search.size {
        found.candidates.retain(|candidate| candidate.size == size);
    }
    found.candidates = rank::pick(found.candidates, ISSUES_SHOWN, ISSUES_PER_PROJECT);
    Ok(found)
}

/// Reads projects in parallel. One that cannot be read is counted and
/// skipped; it is an error only when none could be read.
fn read_projects(
    projects: &[String],
    label: Option<&str>,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Result<Found> {
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let results = Mutex::new(Vec::new());

    // Each worker takes the next unread project until none are left.
    thread::scope(|scope| {
        for _ in 0..WORKERS.min(projects.len()) {
            scope.spawn(|| {
                while let Some(name) = projects.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let result = read_project(name, label);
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
fn read_project(name: &str, label: Option<&str>) -> Result<Vec<Candidate>> {
    let project = github::project(name)?;
    if !rank::is_welcoming(&project) {
        return Ok(Vec::new());
    }
    let now = Utc::now();
    Ok(github::issues(&project.name, label)?
        .into_iter()
        .filter_map(|issue| Candidate::new(issue, project.clone(), now))
        .collect())
}
