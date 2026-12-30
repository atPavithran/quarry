//! Sets up a folder to work on an issue: fork, clone, branch.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use chrono::Utc;

use crate::github::{self, clean};
use crate::handoff;
use crate::process;
use crate::pull::Draft;
use crate::rank::{self, Candidate, Claim};
use crate::track::{Changes, Stage, Work};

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
    fetch_base(&folder)?;
    let branch = branch_name(issue.number, &issue.title);
    let exists = git(Some(&folder), &["rev-parse", "--verify", "--quiet", &branch]).is_ok();
    if exists {
        git(Some(&folder), &["switch", "--quiet", &branch])?;
    } else {
        git(Some(&folder), &["switch", "--quiet", "--create", &branch, BASE])?;
    }

    let mut work = Work { folder, branch, stage: Stage::Started, ..work };
    work.brief = basic_brief(&work);
    Ok(work)
}

/// The project's latest code, under a name that cannot clash with a branch.
const BASE: &str = "refs/quarry/base";

fn fetch_base(folder: &Path) -> Result<()> {
    git(Some(folder), &["fetch", "--quiet", "upstream", &format!("+HEAD:{BASE}")])?;
    Ok(())
}

/// Looks at what you did so far.
pub fn changes(work: &Work) -> Result<Changes> {
    let folder = existing_folder(work)?;
    if git(Some(folder), &["rev-parse", "--verify", "--quiet", BASE]).is_err() {
        fetch_base(folder)?;
    }
    let lines = |text: String| text.lines().map(clean).collect::<Vec<_>>();
    // `upstream` too, in case you fetched and rebased onto something newer.
    let log = ["log", "--max-count=50", "--format=%s", &work.branch];
    let not_yours = ["--not", BASE, "--remotes=upstream", "--"];
    let commits = git(Some(folder), &[&log[..], &not_yours].concat())?;
    // Several issues of one project share a folder, so the files may belong
    // to another one.
    let files = if current_branch(folder)? == work.branch {
        git(Some(folder), &["status", "--porcelain"])?
    } else {
        String::new()
    };
    let files = files.lines().filter_map(|line| line.get(3..)).map(clean).collect();
    let count = ["rev-list", "--count", &work.branch, "--not", "--remotes=origin"];
    let unpushed = git(Some(folder), &[&count[..], &not_yours[1..]].concat())?;
    Ok(Changes { commits: lines(commits), files, unpushed: unpushed.parse().unwrap_or(0) })
}

/// Makes sure the folder is on this issue's branch before you work in it.
pub fn enter(work: &Work) -> Result<()> {
    let folder = existing_folder(work)?;
    let current = current_branch(folder)?;
    if current == work.branch {
        return Ok(());
    }
    if !git(Some(folder), &["status", "--porcelain"])?.is_empty() {
        bail!("{current} has changes that are not committed; commit them first");
    }
    git(Some(folder), &["switch", "--quiet", &work.branch])?;
    Ok(())
}

fn current_branch(folder: &Path) -> Result<String> {
    git(Some(folder), &["branch", "--show-current"])
}

fn existing_folder(work: &Work) -> Result<&Path> {
    if !work.is_set_up() || !work.folder.is_dir() {
        bail!("{} has no folder; it may have been deleted", work.key());
    }
    Ok(&work.folder)
}

/// Reads a project's text file. A link is refused, because it could point at
/// a private file elsewhere on your computer.
fn read_plain(path: &Path) -> Option<String> {
    const LARGEST: u64 = 200_000;
    let about = fs::symlink_metadata(path).ok()?;
    (about.is_file() && about.len() <= LARGEST).then(|| fs::read_to_string(path).ok())?
}

/// Lines about using AI in the project's contributing files.
pub fn ai_rules(folder: &Path) -> Vec<String> {
    const MOST: usize = 10;
    let mut rules = Vec::new();
    for file in top_files(folder) {
        let name = file.to_lowercase();
        if name.contains("ai_policy") || name.contains("ai-policy") {
            rules.push(format!("The project has an AI policy: {file}"));
        }
        let is_guide = ["contributing", "ai_policy", "ai-policy", "agents.md", "pull_request"]
            .iter()
            .any(|sign| name.contains(sign));
        if is_guide && let Some(text) = read_plain(&folder.join(&file)) {
            rules.extend(handoff::ai_rules(&text).iter().map(|rule| clean(rule)));
        }
    }
    rules.truncate(MOST);
    rules
}

/// Writes the handoff file, outside the project so it is never committed,
/// and returns its path and text.
pub fn write_handoff(work: &Work, data_folder: &Path) -> Result<(PathBuf, String)> {
    let (changes, rules) = (changes(work)?, ai_rules(existing_folder(work)?));
    let text = handoff::write(work, &changes, &rules, &draft_path(work, data_folder)?);
    let path = handoff_folder(work, data_folder)?.join("handoff.md");
    write_file(&path, &text)?;
    Ok((path, text))
}

fn write_file(path: &Path, text: &str) -> Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)
            .with_context(|| format!("could not create {}", folder.display()))?;
    }
    fs::write(path, text).with_context(|| format!("could not write {}", path.display()))
}

/// Exists once you or Claude Code wrote a pull request text.
fn draft_path(work: &Work, data_folder: &Path) -> Result<PathBuf> {
    Ok(handoff_folder(work, data_folder)?.join("pull-request.md"))
}

/// The pull request text: the one that was written, or a suggestion.
pub fn draft(work: &Work, data_folder: &Path) -> Result<Draft> {
    let changes = changes(work)?;
    if changes.commits.is_empty() {
        bail!("nothing is committed yet");
    }
    if let Ok(text) = fs::read_to_string(draft_path(work, data_folder)?) {
        return Draft::parse(&text).context("the pull request needs a title on its first line");
    }
    let template = pull_template(existing_folder(work)?);
    Ok(Draft::suggest(work, &changes, template.as_deref()))
}

/// Saves the draft, so it can be edited, and returns where it is.
pub fn save_draft(work: &Work, data_folder: &Path) -> Result<PathBuf> {
    let path = draft_path(work, data_folder)?;
    if !path.exists() {
        write_file(&path, &draft(work, data_folder)?.text())?;
    }
    Ok(path)
}

fn pull_template(folder: &Path) -> Option<String> {
    let files = top_files(folder);
    let file = files.iter().find(|file| {
        let name = file.to_lowercase();
        name.rsplit('/').next() == Some("pull_request_template.md")
    })?;
    read_plain(&folder.join(file)).filter(|text| !text.trim().is_empty())
}

/// Pushes the branch to your fork and opens the pull request.
pub fn raise(work: &Work, draft: &Draft) -> Result<u32> {
    push(work)?;
    let origin = git(Some(existing_folder(work)?), &["config", "remote.origin.url"])?;
    let owner = origin
        .strip_prefix("https://github.com/")
        .and_then(|path| path.split('/').next())
        .with_context(|| format!("{origin} is not a project on GitHub"))?;
    let head = format!("{owner}:{}", work.branch);
    github::create_pull(&work.candidate.issue.repo, &head, draft)
}

/// Deletes the local copy of a merged issue, or only its branch when another
/// issue still uses the folder. Refuses when anything would be lost.
pub fn clean_up(work: &Work, all: &[Work], workspace: &Path) -> Result<()> {
    let folder = existing_folder(work)?;
    let name =
        folder_name(&work.candidate.issue.repo).context("the project has an unusual name")?;
    if folder != workspace.join(name) || fs::symlink_metadata(folder)?.is_symlink() {
        bail!("{} is not in your workspace; delete it yourself", folder.display());
    }
    if !git(Some(folder), &["status", "--porcelain", "--untracked-files=normal"])?.is_empty() {
        bail!("some files are not committed, so nothing was deleted");
    }
    let is_shared =
        all.iter().any(|other| other.folder == work.folder && other.key() != work.key());
    let yours = if is_shared { vec![work.branch.as_str()] } else { vec!["HEAD", "--branches"] };
    let not_only_here = ["--not", BASE, "--remotes", "--"];
    let count = [&["rev-list", "--count"], &yours[..], &not_only_here].concat();
    if git(Some(folder), &count)? != "0" {
        bail!("some commits are only on this computer, so nothing was deleted");
    }
    if is_shared {
        git(Some(folder), &["switch", "--quiet", "--detach", BASE])?;
        git(Some(folder), &["branch", "--quiet", "-D", &work.branch])?;
        return Ok(());
    }
    if !git(Some(folder), &["stash", "list"])?.is_empty() {
        bail!("there is stashed work, so nothing was deleted");
    }
    fs::remove_dir_all(folder).with_context(|| format!("could not delete {}", folder.display()))
}

/// Pushes the branch to your fork. Never forces, so nothing there is lost.
pub fn push(work: &Work) -> Result<()> {
    let refs = format!("refs/heads/{0}:refs/heads/{0}", work.branch);
    let result =
        git(Some(existing_folder(work)?), &["push", "--quiet", "--set-upstream", "origin", &refs]);
    match result {
        Err(error) if error.to_string().contains("`workflow` scope") => {
            bail!(
                "GitHub needs one more permission for this push; run: gh auth refresh -s workflow"
            )
        }
        result => result.map(|_| ()),
    }
}

/// Each issue has its own folder, so Claude sees only that one.
fn handoff_folder(work: &Work, data_folder: &Path) -> Result<PathBuf> {
    let issue = &work.candidate.issue;
    let name = folder_name(&issue.repo).context("the project has an unusual name")?;
    Ok(data_folder.join("handoffs").join(format!("{name}-{}", issue.number)))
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
    // Hooks and file watchers are programs a project may have set up, and
    // quarry never runs those.
    command.args(["-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false"]);
    command.args(arguments).env("GIT_TERMINAL_PROMPT", "0");
    let output = process::run(&mut command, None)?;
    if !output.status.success() {
        bail!("git failed: {}", clean(&String::from_utf8_lossy(&output.stderr)));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim_end().to_string())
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
         Commit your work, then open the issue in quarry.\n",
        title = issue.title,
        key = issue.key(),
        url = issue.url,
        folder = work.folder.display(),
        branch = work.branch,
        body = match handoff::quote(&issue.body) {
            body if body.is_empty() => String::from("(no description)"),
            body => body,
        },
        rules = list(rules),
        language = work.candidate.project.language_name(),
        setup = list(setup),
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
    fn cleaning_up_never_loses_work() {
        let workspace = std::env::temp_dir().join(format!("quarry-clean-{}", std::process::id()));
        let _ = fs::remove_dir_all(&workspace);
        let folder = workspace.join("acme__tool");
        fs::create_dir_all(&folder).unwrap();
        let run = |arguments: &[&str]| {
            let who = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
            git(Some(&folder), &[&who[..], arguments].concat()).unwrap();
        };
        run(&["init", "--quiet", "--initial-branch=main"]);
        run(&["commit", "--quiet", "--allow-empty", "--message=first"]);
        run(&["update-ref", BASE, "HEAD"]);
        run(&["switch", "--quiet", "--create", "issue-1"]);
        let mut work = crate::track::samples::work("acme/tool", 1);
        work.folder = folder.clone();

        fs::write(folder.join("new.txt"), "x").unwrap();
        assert!(clean_up(&work, &[], &workspace).is_err(), "a file is not committed");
        run(&["add", "."]);
        run(&["commit", "--quiet", "--message=second"]);
        assert!(clean_up(&work, &[], &workspace).is_err(), "a commit is not pushed");
        run(&["update-ref", "refs/remotes/origin/issue-1", "HEAD"]);
        assert!(clean_up(&work, &[], Path::new("/elsewhere")).is_err(), "not the workspace");

        let mut other = work.clone();
        other.candidate.issue.number = 2;
        clean_up(&work, &[work.clone(), other], &workspace).unwrap();
        assert!(folder.exists(), "another issue uses it");
        run(&["switch", "--quiet", "--create", "issue-1", "refs/remotes/origin/issue-1"]);
        clean_up(&work, &[work.clone()], &workspace).unwrap();
        assert!(!folder.exists());
        fs::remove_dir_all(&workspace).unwrap();
    }

    #[test]
    fn branch_names_are_short_and_plain() {
        assert_eq!(branch_name(42, "Fix the timer!"), "issue-42-fix-the-timer");
        assert_eq!(branch_name(7, "修复"), "issue-7");
        assert!(branch_name(1, &"word ".repeat(50)).len() <= 40);
    }
}
