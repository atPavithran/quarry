//! Entry point for the `quarry` command.

mod discover;
mod github;
mod issues;
mod output;
mod rank;
mod search;

use std::io::IsTerminal;

use anyhow::Result;
use chrono::Utc;
use clap::{Parser, Subcommand};

use rank::Candidate;
use search::Search;

/// Find open source issues worth working on.
#[derive(Parser)]
#[command(version, arg_required_else_help = true)]
struct Cli {
    #[command(subcommand)]
    command: Task,
}

#[derive(Subcommand)]
enum Task {
    /// Find issues by language, framework or topic
    ///
    /// Filters: size:small, stars:5000, label:bug
    Find {
        /// Such as: rust llm size:small
        #[arg(required = true)]
        words: Vec<String>,
    },
    /// List one project's unclaimed issues, best first
    Repo {
        /// Such as astral-sh/uv
        name: String,
    },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Task::Find { words } => find(&words.join(" ")),
        Task::Repo { name } => list_project(&name),
    }
}

/// Projects with fewer stars are left out unless the search says otherwise.
const MIN_STARS: u32 = 1_000;

fn find(words: &str) -> Result<()> {
    let search = Search::parse(words)?;
    let found = discover::find(&search, MIN_STARS, &show_progress)?;
    if std::io::stderr().is_terminal() {
        eprintln!();
    }
    print!("{}", output::candidates(&found.candidates));
    if found.failed > 0 {
        eprintln!("{} projects could not be read and were skipped.", found.failed);
    }
    Ok(())
}

fn show_progress(done: usize, total: usize) {
    if std::io::stderr().is_terminal() {
        eprint!("\rReading projects: {done}/{total}");
    }
}

fn list_project(name: &str) -> Result<()> {
    let project = github::project(name)?;
    println!("{} · {} · {}", project.name, project.description, project.merge_summary());
    if !rank::is_welcoming(&project) {
        println!("Careful: this project rarely merges outside work.");
    }

    let found = github::issues(&project.name, None)?
        .into_iter()
        .filter_map(|issue| Candidate::new(issue, project.clone(), Utc::now()))
        .collect();
    print!("{}", output::candidates(&rank::pick(found, 20, 20)));
    Ok(())
}
