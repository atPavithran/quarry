//! Runs other programs.

use std::io::Write;
use std::process::{Command, Output, Stdio};

use anyhow::{Context, Result};

/// Runs a program to the end, giving it `input` to read.
///
/// Arguments are always passed as a list, so text from GitHub can never be
/// read as a shell command.
pub fn run(command: &mut Command, input: Option<&str>) -> Result<Output> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("could not run {name}; is it installed?"))?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        // A program that fails early stops reading; its own error is more useful.
        let _ = stdin.write_all(input.as_bytes());
    }
    child.wait_with_output().with_context(|| format!("{name} stopped unexpectedly"))
}
