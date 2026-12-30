//! Entry point for the `quarry` command.

mod github;
mod issues;
mod output;
mod rank;

use anyhow::Result;
use chrono::Utc;
use clap::{Parser, Subcommand};

use rank::Candidate;

/// Find open source issues worth working on.
#[derive(Parser)]
#[command(version, arg_required_else_help = true)]
struct Cli {
    #[command(subcommand)]
    command: Task,
}

#[derive(Subcommand)]
enum Task {
    /// List one project's unclaimed issues, best first
    Repo {
        /// Such as astral-sh/uv
        name: String,
    },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Task::Repo { name } => list_project(&name),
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
