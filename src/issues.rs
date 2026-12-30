//! What an issue is, and how it reads as text.

/// An open issue we might suggest.
pub struct Issue {
    pub repo: String,
    pub number: u32,
    pub title: String,
    pub language: String,
}

impl Issue {
    /// One line for a list, such as `tokio-rs/tokio #42  Fix the timer  (Rust)`.
    pub fn line(&self) -> String {
        format!(
            "{} #{}  {}  ({})",
            self.repo, self.number, self.title, self.language
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_shows_repo_number_title_and_language() {
        let issue = Issue {
            repo: String::from("tokio-rs/tokio"),
            number: 42,
            title: String::from("Fix the timer"),
            language: String::from("Rust"),
        };

        assert_eq!(issue.line(), "tokio-rs/tokio #42  Fix the timer  (Rust)");
    }

    #[test]
    fn line_works_for_any_language() {
        let issue = Issue {
            repo: String::from("fastapi/fastapi"),
            number: 7,
            title: String::from("Handle empty config"),
            language: String::from("Python"),
        };

        assert_eq!(
            issue.line(),
            "fastapi/fastapi #7  Handle empty config  (Python)"
        );
    }
}
