//! Sets up a folder to work on an issue: fork, clone, branch.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use chrono::Utc;

use crate::github::{self, clean};
use crate::process;
use crate::rank::{self, Candidate, Claim};
use crate::track::{Stage, Work};

/// Looks up an issue to keep in My work, without setting anything up.
pub fn find(repo: &str, number: u32) -> Result<Work> {
    let project = github::project(repo)?;
    let issue = github::issue(&project.name, number)?;
    Ok(Work::saved(Candidate::chosen(issue, project, Utc::now()), Utc::now()))
}

/// Sets up a suggested issue, unless someone took it in the meantime.
pub fn start(candidate: &Candidate, workspace: &Path) -> Result<Work> {
    let issue = github::issue(&candidate.issue.repo, candidate.issue.number)?;
    if rank::claim(&issue, Utc::now()) == Claim::Taken {
        bail!("someone has just taken {}", issue.key());
    }
    set_up(Work::saved(Candidate { issue, ..candidate.clone() }, Utc::now()), workspace)
}

/// Forks the project on GitHub and prepares a local branch.
///
/// Nothing from the project is run: installing and testing are left to you.
pub fn set_up(work: Work, workspace: &Path) -> Result<Work> {
    let issue = &work.candidate.issue;
    let repo = issue.repo.as_str();
    let folder = workspace.join(folder_name(repo).context("the project has an unusual name")?);

    let upstream = format!("https://github.com/{repo}.git");
    if folder.exists() {
        // `git remote get-url` would apply your URL rewriting rules.
        let known = git(Some(&folder), &["config", "remote.upstream.url"]);
        if known.ok().as_deref() != Some(upstream.as_str()) {
            bail!("{} already exists and is something else", folder.display());
        }
    } else {
        fs::create_dir_all(workspace)
            .with_context(|| format!("could not create {}", workspace.display()))?;
        let me = github::me()?;
        let fork = github::fork(repo, &me)?;
        clone(&fork, &folder)?;
        git(Some(&folder), &["remote", "add", "upstream", &upstream])?;
        set_identity(&folder, &me)?;
    }

    // Start from the project's latest code; an older fork may be behind.
    git(Some(&folder), &["fetch", "--quiet", "upstream", "HEAD"])?;
    let branch = branch_name(issue.number, &issue.title);
    let exists = git(Some(&folder), &["rev-parse", "--verify", "--quiet", &branch]).is_ok();
    if exists {
        git(Some(&folder), &["switch", "--quiet", &branch])?;
    } else {
        git(Some(&folder), &["switch", "--quiet", "--create", &branch, "FETCH_HEAD"])?;
    }

    let mut work = Work { folder, branch, stage: Stage::Started, ..work };
    work.brief = basic_brief(&work);
    Ok(work)
}

fn clone(fork: &str, folder: &Path) -> Result<()> {
    let url = format!("https://github.com/{fork}.git");
    let target = folder.to_str().context("the folder name is not valid text")?;
    // Pushing uses your `gh` login. The empty value drops other helpers first.
    let helper = "credential.https://github.com.helper=";
    let login = format!("{helper}!gh auth git-credential");
    let arguments = [
        "clone",
        "--quiet",
        "--filter=blob:none",
        "--config",
        helper,
        "--config",
        &login,
        "--",
        &url,
        target,
    ];
    // GitHub needs a moment before a new fork can be cloned.
    const ATTEMPTS: u32 = 6;
    for attempt in 1.. {
        match git(None, &arguments) {
            Ok(_) => break,
            Err(error) if attempt == ATTEMPTS => return Err(error),
            Err(_) => thread::sleep(Duration::from_secs(2)),
        }
    }
    Ok(())
}

/// Git refuses to commit without a name. If you never set one, use your
/// GitHub account and its private address, for this folder only.
fn set_identity(folder: &Path, me: &github::Account) -> Result<()> {
    if git(Some(folder), &["config", "user.email"]).is_err() {
        let email = format!("{}+{}@users.noreply.github.com", me.id, me.login);
        git(Some(folder), &["config", "user.email", &email])?;
        git(Some(folder), &["config", "user.name", &me.login])?;
    }
    Ok(())
}

fn git(folder: Option<&Path>, arguments: &[&str]) -> Result<String> {
    let mut command = Command::new("git");
    if let Some(folder) = folder {
        command.arg("-C").arg(folder);
    }
    command.args(arguments).env("GIT_TERMINAL_PROMPT", "0");
    let output = process::run(&mut command, None)?;
    if !output.status.success() {
        bail!("git failed: {}", clean(&String::from_utf8_lossy(&output.stderr)));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Turns `owner/name` into one folder name, or `None` if it could end up
/// anywhere other than directly inside the workspace.
fn folder_name(repo: &str) -> Option<String> {
    let (owner, name) = repo.split_once('/')?;
    let is_safe = is_safe_part(owner.as_bytes()) && is_safe_part(name.as_bytes());
    is_safe.then(|| format!("{owner}__{name}"))
}

/// Only what GitHub allows in names, and never `.`, `..` or an option.
fn is_safe_part(part: &[u8]) -> bool {
    !part.is_empty()
        && part[0] != b'-'
        && part != b"."
        && part != b".."
        && part.iter().all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(byte))
}

/// Such as `issue-42-fix-the-timer`.
fn branch_name(number: u32, title: &str) -> String {
    const LONGEST: usize = 40;
    let mut name = format!("issue-{number}");
    for word in title.to_lowercase().split(|c: char| !c.is_ascii_alphanumeric()) {
        if !word.is_empty() && name.len() + 1 + word.len() <= LONGEST {
            name.push('-');
            name.push_str(word);
        }
    }
    name
}

/// Writes the brief that needs no AI, from the issue and the files in the
/// project's top folders.
pub fn basic_brief(work: &Work) -> String {
    let issue = &work.candidate.issue;
    let files = top_files(&work.folder);
    let having = |signs: &[&str]| -> Vec<&str> {
        let is_wanted = |file: &&String| {
            let file = file.to_lowercase();
            signs.iter().any(|sign| file.contains(sign))
        };
        files.iter().filter(is_wanted).map(String::as_str).collect()
    };
    let list = |files: Vec<&str>| {
        if files.is_empty() {
            String::from("- none found\n")
        } else {
            files.iter().map(|file| format!("- {file}\n")).collect()
        }
    };
    let rules = having(&["contributing", "ai_policy", "ai-policy", "code_of_conduct", "cla.md"]);
    let setup = having(&[
        "cargo.toml",
        "package.json",
        "pyproject.toml",
        "requirements.txt",
        "go.mod",
        "pom.xml",
        "build.gradle",
        "gemfile",
        "composer.json",
        "cmakelists.txt",
        "makefile",
        "justfile",
        "dockerfile",
        "flake.nix",
        "mise.toml",
        "development.md",
        "readme.md",
    ]);

    format!(
        "# {title}\n\n{key} · {url}\n\n\
         Folder: {folder}\nBranch: {branch}\n\n\
         ## The issue\n\n{body}\n\n\
         ## Read these first\n\n{rules}\n\
         ## Stack and setup ({language})\n\n{setup}\n\
         ## Before you code\n\n\
         - Comment on the issue to say you are taking it.\n\
         - For a large change, agree on the approach with a maintainer first.\n\n\
         ## When it is ready\n\n\
         git push -u origin {branch}\ngh pr create --repo {repo}\n",
        title = issue.title,
        key = issue.key(),
        url = issue.url,
        folder = work.folder.display(),
        branch = work.branch,
        body = if issue.body.trim().is_empty() { "(no description)" } else { issue.body.trim() },
        rules = list(rules),
        language = work.candidate.project.language_name(),
        setup = list(setup),
        repo = issue.repo,
    )
}

/// Files in the project's root, `.github` and `docs`.
fn top_files(folder: &Path) -> Vec<String> {
    let mut files: Vec<String> = ["", ".github", "docs"]
        .iter()
        .filter_map(|part| Some((part, fs::read_dir(folder.join(part)).ok()?)))
        .flat_map(|(part, entries)| {
            entries.flatten().filter(|entry| entry.path().is_file()).map(move |entry| {
                PathBuf::from(part).join(entry.file_name()).to_string_lossy().into_owned()
            })
        })
        .map(|file| clean(&file))
        .collect();
    files.sort();
    files
}

/// Checks every possible name up to 5 bytes, not just examples.
#[cfg(kani)]
mod proofs {
    use super::*;

    #[kani::proof]
    #[kani::unwind(7)]
    fn accepted_names_stay_inside_the_workspace() {
        let bytes: [u8; 5] = kani::any();
        let length: usize = kani::any();
        kani::assume(length <= bytes.len());
        let part = &bytes[..length];
        if is_safe_part(part) {
            assert!(!part.is_empty());
            assert!(part != b"." && part != b"..");
            assert!(part[0] != b'-');
            for byte in part {
                assert!(*byte != b'/' && *byte != b'\\' && *byte != 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_stay_inside_the_workspace() {
        assert_eq!(folder_name("acme/tool.rs").as_deref(), Some("acme__tool.rs"));
        for bad in ["acme", "acme/..", "../tool", "a/b/c", "-x/tool", "/tool", "a/", "a b/c"] {
            assert_eq!(folder_name(bad), None, "{bad}");
        }
    }

    #[test]
    fn branch_names_are_short_and_plain() {
        assert_eq!(branch_name(42, "Fix the timer!"), "issue-42-fix-the-timer");
        assert_eq!(branch_name(7, "修复"), "issue-7");
        assert!(branch_name(1, &"word ".repeat(50)).len() <= 40);
    }
}
