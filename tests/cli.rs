//! Runs the real binary, the way a user would.

use std::process::Command;

#[test]
fn prints_its_name() {
    let output = Command::new(env!("CARGO_BIN_EXE_quarry"))
        .output()
        .expect("quarry should start");

    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.starts_with("quarry"), "unexpected output: {text}");
}
