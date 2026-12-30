//! Runs the real program, the way a user would. A stand-in `gh` answers
//! instead of GitHub, so these tests need no network or login.

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

/// A private folder holding stand-in programs.
struct Sandbox(PathBuf);

impl Sandbox {
    fn new(name: &str) -> Self {
        let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    fn with_program(self, name: &str, script: &str) -> Self {
        let path = self.0.join(name);
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        self
    }

    fn run(&self, arguments: &[&str]) -> Output {
        self.run_with(arguments, "")
    }

    fn run_with(&self, arguments: &[&str], input: &str) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_quarry"))
            .args(arguments)
            .env("PATH", format!("{}:/usr/bin:/bin", self.0.display()))
            .env("QUARRY_HOME", self.0.join("home"))
            .env("GIT_CONFIG_GLOBAL", self.0.join("gitconfig"))
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Fails when the program ended without reading, which is fine.
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        child.wait_with_output().unwrap()
    }

    /// Runs one more program in the sandbox's copy of `acme/tool`.
    fn shell(&self, script: &str) -> String {
        let output = Command::new("sh")
            .args(["-e", "-c", script])
            .current_dir(self.0.join("oss/acme__tool"))
            .env("GIT_CONFIG_GLOBAL", self.0.join("gitconfig"))
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", stderr(&output));
        stdout(&output)
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Answers searches, project questions and issue questions with saved data.
fn fake_github() -> String {
    let data = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data");
    format!(
        r#"case "$*" in
*"api user"*) echo '{{"login":"me","id":7}}'; exit ;;
*repos/acme/tool/forks*) echo '{{"full_name":"me/tool"}}'; exit ;;
*"api repos/acme/tool") echo '{{"default_branch":"main"}}'; exit ;;
*repos/acme/tool/pulls*) cat > "$(dirname "$0")/opened"; echo '{{"number":5}}'; exit ;;
*search/repositories*) echo '{{"items":[{{"full_name":"acme/tool"}}]}}'; exit ;;
esac
case "$(cat)" in
*headRefName*) cat {data}/snapshot.json ;;
*pullRequests\(*) cat {data}/project.json ;;
*'issue(number'*) cat {data}/issue.json ;;
*) cat {data}/issues.json ;;
esac"#
    )
}

#[test]
fn shows_its_version() {
    let output = Sandbox::new("version").run(&["--version"]);
    assert!(output.status.success());
    assert!(stdout(&output).starts_with("quarry "));
}

#[test]
fn lists_unclaimed_issues_of_a_project() {
    let output =
        Sandbox::new("repo").with_program("gh", &fake_github()).run(&["repo", "acme/tool"]);

    let text = stdout(&output);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(text.contains("acme/tool#1  Fix the empty config crash"), "{text}");
    assert!(!text.contains("acme/tool#2"), "assigned issues are hidden: {text}");
}

#[test]
fn finds_issues_by_language() {
    let sandbox = Sandbox::new("find").with_program("gh", &fake_github());

    let text = stdout(&sandbox.run(&["find", "go"]));
    assert!(text.contains("acme/tool#1"), "{text}");

    let text = stdout(&sandbox.run(&["find", "go", "size:large"]));
    assert!(text.contains("No unclaimed issues found"), "{text}");
}

#[test]
fn refresh_saves_a_list_for_later() {
    let sandbox = Sandbox::new("refresh").with_program("gh", &fake_github());

    assert!(stdout(&sandbox.run(&["list"])).contains("Nothing saved yet"));
    let refresh = sandbox.run(&["refresh"]);
    assert!(refresh.status.success(), "{}", stderr(&refresh));
    assert!(stdout(&sandbox.run(&["list"])).contains("acme/tool#1"));
}

#[test]
fn blocked_projects_are_never_shown() {
    let sandbox = Sandbox::new("blocks").with_program("gh", &fake_github());
    fs::create_dir_all(sandbox.0.join("home")).unwrap();
    fs::write(sandbox.0.join("home/config.toml"), "blocks = [\"Acme/Tool\"]").unwrap();

    let output = sandbox.run(&["find", "go"]);
    assert!(stdout(&output).contains("No unclaimed issues found"), "{}", stdout(&output));
}

#[test]
fn the_app_needs_a_terminal() {
    let output = Sandbox::new("no-terminal").run(&[]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("quarry list"), "{}", stderr(&output));
}

/// Creates `acme/tool` and its fork on disk, and points github.com at them.
fn with_git_projects(sandbox: Sandbox) -> Sandbox {
    let folder = sandbox.0.display();
    let script = format!(
        "set -e; cd {folder}; mkdir -p git/me git/acme home
         printf '[user]\\n name = t\\n email = t@example.com\\n' > gitconfig
         git init -q -b main work; cd work; echo hi > README.md; echo rules > CONTRIBUTING.md
         git add .; git commit -q -m first; cd ..
         git clone -q --bare work git/acme/tool.git; git clone -q --bare work git/me/tool.git
         printf '[url \"file://{folder}/git/\"]\\n insteadOf = https://github.com/\\n' > gitconfig
         echo 'workspace = \"{folder}/oss\"' > home/config.toml"
    );
    let output = Command::new("sh")
        .args(["-c", &script])
        .env("GIT_CONFIG_GLOBAL", sandbox.0.join("gitconfig"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    sandbox
}

#[test]
fn starting_an_issue_prepares_a_branch() {
    let sandbox = with_git_projects(Sandbox::new("start").with_program("gh", &fake_github()));

    let output = sandbox.run(&["start", "acme/tool#1"]);

    let text = stdout(&output);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(text.contains("Branch: issue-1-fix-the-empty-config-crash"), "{text}");
    assert!(text.contains("- CONTRIBUTING.md"), "{text}");

    let git = |arguments: &[&str]| {
        let output = Command::new("git")
            .arg("-C")
            .arg(sandbox.0.join("oss/acme__tool"))
            .args(arguments)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        stdout(&output).trim().to_string()
    };
    assert_eq!(git(&["branch", "--show-current"]), "issue-1-fix-the-empty-config-crash");
    assert!(!git(&["rev-parse", "refs/quarry/base"]).is_empty());
    assert_eq!(git(&["config", "remote.origin.url"]), "https://github.com/me/tool.git");
    assert_eq!(git(&["config", "remote.upstream.url"]), "https://github.com/acme/tool.git");
    assert_eq!(git(&["config", "user.email"]), "7+me@users.noreply.github.com");

    let again = sandbox.run(&["start", "acme/tool#1"]);
    assert!(again.status.success(), "starting twice is fine: {}", stderr(&again));
}

#[test]
fn news_about_a_started_issue_is_told_once() {
    let sandbox = with_git_projects(
        Sandbox::new("check")
            .with_program("gh", &fake_github())
            .with_program("notify-send", "echo \"$*\" >> \"$(dirname \"$0\")/notifications\""),
    );
    assert!(stdout(&sandbox.run(&["check"])).contains("Nothing new"));
    assert!(sandbox.run(&["start", "acme/tool#1"]).status.success());

    let first = stdout(&sandbox.run(&["check"]));
    assert!(first.contains("acme/tool#1: ann asked for changes"), "{first}");
    let second = stdout(&sandbox.run(&["check"]));
    assert!(second.contains("Nothing new"), "{second}");

    let notifications = fs::read_to_string(sandbox.0.join("notifications")).unwrap();
    assert_eq!(notifications.lines().count(), 1, "{notifications}");
}

#[test]
fn an_issue_can_be_added_by_its_link_and_started_later() {
    let sandbox = with_git_projects(Sandbox::new("add").with_program("gh", &fake_github()));
    let link = "https://github.com/acme/tool/issues/1#issuecomment-9";

    assert!(stdout(&sandbox.run(&["add", link])).contains("Added acme/tool#1"));
    assert!(!sandbox.0.join("oss").exists(), "nothing is set up yet");
    assert!(stdout(&sandbox.run(&["add", link])).contains("already"));

    let started = sandbox.run(&["start", link]);
    assert!(started.status.success(), "{}", stderr(&started));
    assert!(sandbox.0.join("oss/acme__tool").exists());
}

#[test]
fn a_pull_request_is_sent_only_after_a_yes() {
    let sandbox = with_git_projects(Sandbox::new("raise").with_program("gh", &fake_github()));
    assert!(sandbox.run(&["start", "acme/tool#1"]).status.success());
    let early = sandbox.run_with(&["raise", "acme/tool#1"], "y\n");
    assert!(stderr(&early).contains("nothing is committed"), "{}", stderr(&early));

    // A hook the project installed must not run when quarry pushes.
    sandbox.shell(
        "mkdir hooks; printf '#!/bin/sh\\ntouch ran\\nexit 1\\n' > hooks/pre-push
         chmod +x hooks/pre-push; git config core.hooksPath hooks
         echo fixed >> README.md; git commit -q -m 'Fix the crash' README.md",
    );
    let refused = sandbox.run_with(&["raise", "acme/tool#1"], "\n");
    assert!(stdout(&refused).contains("Nothing was sent"), "{}", stderr(&refused));
    assert!(!sandbox.0.join("opened").exists());

    let raised = sandbox.run_with(&["raise", "acme/tool#1"], "y\n");
    assert!(stdout(&raised).contains("/acme/tool/pull/5"), "{}", stderr(&raised));
    let opened = fs::read_to_string(sandbox.0.join("opened")).unwrap();
    assert!(opened.contains(r#""head":"me:issue-1-fix-the-empty-config-crash""#), "{opened}");
    assert!(opened.contains("Fix the crash") && opened.contains("Closes #1"), "{opened}");
    assert!(!sandbox.0.join("oss/acme__tool/ran").exists(), "the project's hook was run");
    let pushed = sandbox.shell("git ls-remote origin issue-1-fix-the-empty-config-crash");
    assert!(!pushed.is_empty(), "the branch is on the fork");

    let twice = sandbox.run_with(&["raise", "acme/tool#1"], "y\n");
    assert!(stderr(&twice).contains("already has a pull request"));
}

#[test]
fn a_folder_that_is_something_else_is_left_alone() {
    let sandbox = with_git_projects(Sandbox::new("occupied").with_program("gh", &fake_github()));
    let folder = sandbox.0.join("oss/acme__tool");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("mine.txt"), "keep me").unwrap();

    let output = sandbox.run(&["start", "acme/tool#1"]);

    assert!(!output.status.success());
    assert!(stderr(&output).contains("already exists"), "{}", stderr(&output));
    assert_eq!(fs::read_to_string(folder.join("mine.txt")).unwrap(), "keep me");
}

#[test]
fn a_missing_login_is_explained() {
    let script = "cat > /dev/null; echo 'please run: gh auth login' >&2; exit 4";
    let output = Sandbox::new("login").with_program("gh", script).run(&["repo", "acme/tool"]);

    assert!(!output.status.success());
    assert!(stderr(&output).contains("gh is not logged in"), "{}", stderr(&output));
}
