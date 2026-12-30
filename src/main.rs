//! Entry point for the `quarry` command.

mod ai;
mod config;
mod discover;
mod github;
mod handoff;
mod issues;
mod nudge;
mod output;
mod process;
mod pull;
mod rank;
mod search;
mod store;
mod track;
mod tui;
mod workspace;

use std::io::{IsTerminal, Write};

use anyhow::{Context, Result, bail};
use chrono::Utc;
use clap::{Parser, Subcommand};

use config::Config;
use issues::parse_link;
use rank::{Candidate, Claim};
use search::Search;
use store::{FOR_YOU, Mark, Store};

/// Find open source issues worth working on.
///
/// Run it without a command to open the full-screen app.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Task>,

    /// Open the app with AI review on, without asking
    #[arg(long, conflicts_with = "no_ai")]
    ai: bool,

    /// Open the app with AI review off, without asking
    #[arg(long)]
    no_ai: bool,
}

#[derive(Subcommand)]
enum Task {
    /// Show the saved "For you" list
    List,
    /// Look for new "For you" issues
    Refresh,
    /// Find issues by language, framework or topic
    ///
    /// Filters: size:small, stars:5000, label:bug
    Find {
        /// Such as: rust llm size:small
        #[arg(required = true)]
        words: Vec<String>,
    },
    /// Check on started issues, and notify you about anything new
    Check,
    /// Fork a project, clone it and make a branch for one issue
    Start {
        /// A link to the issue, or acme/tool#42
        issue: String,
    },
    /// Keep an issue in My work, without setting anything up
    Add {
        /// A link to the issue, or acme/tool#42
        issue: String,
    },
    /// Push your work and open a pull request, after you confirm
    Raise {
        /// A link to the issue, or acme/tool#42
        issue: String,
    },
    /// Show a blocked project again
    Unblock {
        /// Such as acme/tool
        name: String,
    },
    /// List one project's unclaimed issues, best first
    Repo {
        /// Such as astral-sh/uv
        name: String,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let Some(task) = cli.command else {
        if !std::io::stdout().is_terminal() {
            bail!("the app needs a terminal; try `quarry list` or `quarry --help`");
        }
        let ai_choice = match (cli.ai, cli.no_ai) {
            (true, _) => Some(true),
            (_, true) => Some(false),
            _ => None,
        };
        return tui::run(config::data_folder()?, Config::load()?, ai_choice);
    };
    match task {
        Task::List => list(),
        Task::Refresh => refresh(),
        Task::Find { words } => find(&words.join(" ")),
        Task::Check => check(),
        Task::Start { issue } => start(&issue),
        Task::Add { issue } => add(&issue),
        Task::Raise { issue } => raise(&issue),
        Task::Unblock { name } => Store::open(&config::data_folder()?)?.unmark(&name, Mark::Block),
        Task::Repo { name } => list_project(&name),
    }
}

fn list() -> Result<()> {
    match Store::open(&config::data_folder()?)?.feed(FOR_YOU)? {
        Some(feed) => print!("{}", output::candidates(&feed.candidates)),
        None => println!("Nothing saved yet. Run `quarry refresh` first."),
    }
    Ok(())
}

fn check() -> Result<()> {
    let news = nudge::check(&Store::open(&config::data_folder()?)?)?;
    if news.is_empty() {
        println!("Nothing new.");
    }
    for item in &news {
        println!("{}: {}", item.issue, item.text);
        if let Err(error) = nudge::notify(item) {
            eprintln!("could not show a notification: {error:#}");
        }
    }
    Ok(())
}

fn start(key: &str) -> Result<()> {
    let (repo, number) = parse_link(key)?;
    let store = Store::open(&config::data_folder()?)?;
    let work = workspace::find(&repo, number)?;
    let known = store.work()?.into_iter().find(|known| known.key() == work.key());
    if known.is_none() && work.candidate.claim == Claim::Taken {
        bail!("{} is taken; to work on it anyway, add it first: quarry add {key}", work.key());
    }
    let work = workspace::set_up(known.unwrap_or(work), &Config::load()?.workspace()?)?;
    store.save_work(&work)?;
    println!("{}", work.brief);
    Ok(())
}

fn add(link: &str) -> Result<()> {
    let (repo, number) = parse_link(link)?;
    let store = Store::open(&config::data_folder()?)?;
    let work = workspace::find(&repo, number)?;
    if store.add_work(&work)? {
        println!("Added {}: {}", work.key(), work.candidate.issue.title);
    } else {
        println!("{} is already in My work.", work.key());
    }
    Ok(())
}

fn raise(link: &str) -> Result<()> {
    let (repo, number) = parse_link(link)?;
    let folder = config::data_folder()?;
    let store = Store::open(&folder)?;
    let key = format!("{repo}#{number}");
    let work = store
        .work()?
        .into_iter()
        .find(|work| work.key().eq_ignore_ascii_case(&key))
        .with_context(|| format!("{key} is not in My work"))?;
    if let Some(number) = work.pull_request {
        bail!("it already has a pull request: #{number}");
    }
    let draft = workspace::draft(&work, &folder)?;
    println!("{}", draft.text());
    print!("Push {} and open this pull request on {repo}? [y/N] ", work.branch);
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if !answer.trim().eq_ignore_ascii_case("y") {
        println!("Nothing was sent.");
        return Ok(());
    }
    let number = workspace::raise(&work, &draft)?;
    store.update_work(&work.key(), |work| work.raised(number))?;
    println!("Opened https://github.com/{repo}/pull/{number}");
    Ok(())
}

fn refresh() -> Result<()> {
    let store = Store::open(&config::data_folder()?)?;
    let config = store.with_marks(&Config::load()?)?;
    let refreshed = discover::refresh(&store, &config, &show_progress)?;
    store.save_feed(FOR_YOU, &refreshed.feed)?;
    finish_progress(refreshed.failed);
    println!("Done. See the list with `quarry list`.");
    Ok(())
}

fn find(words: &str) -> Result<()> {
    let search = Search::parse(words)?;
    let config = Store::open(&config::data_folder()?)?.with_marks(&Config::load()?)?;
    let found = discover::find(&search, &config, &show_progress)?;
    finish_progress(found.failed);
    print!("{}", output::candidates(&found.candidates));
    Ok(())
}

fn finish_progress(failed: usize) {
    if std::io::stderr().is_terminal() {
        eprintln!();
    }
    if failed > 0 {
        eprintln!("{failed} projects could not be read and were skipped.");
    }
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
