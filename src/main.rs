//! Entry point for the `quarry` command.

mod issues;
use issues::Issue;

fn main() {
    let issue: Issue = Issue {
        repo: String::from("tokio-rs/tokio"),
        number: 42,
        title: String::from("Fix the timer"),
        language: String::from("Rust"),
    };

    println!("quarry");
    println!("-------");
    println!("{}", issue.line());
}
