//! Runs the real program, the way a user would. A stand-in `gh` answers
//! instead of GitHub, so these tests need no network or login.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};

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
        Command::new(env!("CARGO_BIN_EXE_quarry"))
            .args(arguments)
            .env("PATH", format!("{}:/usr/bin:/bin", self.0.display()))
            .env("QUARRY_HOME", self.0.join("home"))
            .output()
            .unwrap()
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
*search/repositories*) echo '{{"items":[{{"full_name":"acme/tool"}}]}}'; exit ;;
esac
case "$(cat)" in
*pullRequests\(*) cat {data}/project.json ;;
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

#[test]
fn a_missing_login_is_explained() {
    let script = "cat > /dev/null; echo 'please run: gh auth login' >&2; exit 4";
    let output = Sandbox::new("login").with_program("gh", script).run(&["repo", "acme/tool"]);

    assert!(!output.status.success());
    assert!(stderr(&output).contains("gh is not logged in"), "{}", stderr(&output));
}
