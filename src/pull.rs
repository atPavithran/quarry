//! The title and description of a pull request, before it is opened.

use crate::track::{Changes, Work};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub title: String,
    pub body: String,
}

impl Draft {
    /// The first line is the title, the rest is the description.
    /// `None` when there is no title.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (title, body) = text.split_once('\n').unwrap_or((text, ""));
        let title = title.trim_start_matches(['#', ' ']).trim();
        (!title.is_empty()).then(|| Self { title: title.into(), body: body.trim().into() })
    }

    pub fn text(&self) -> String {
        format!("{}\n\n{}\n", self.title, self.body)
    }

    /// A first version from your commits, in the project's own template if it
    /// has one.
    pub fn suggest(work: &Work, changes: &Changes, template: Option<&str>) -> Self {
        let issue = &work.candidate.issue;
        let title = match changes.commits.as_slice() {
            [only] => only.clone(),
            _ => issue.title.clone(),
        };
        let start = match template {
            Some(template) => template.trim().to_string(),
            None => {
                let commits: Vec<String> =
                    changes.commits.iter().rev().map(|commit| format!("- {commit}")).collect();
                format!("## What changed\n\n{}", commits.join("\n"))
            }
        };
        Self { title, body: format!("{start}\n\nCloses #{}", issue.number) }
    }

    /// Whether GitHub will connect the pull request to its issue.
    pub fn mentions(&self, number: u32) -> bool {
        let number = number.to_string();
        let mut words = self
            .body
            .split(|c: char| !c.is_ascii_digit() && c != '#' && c != '/')
            .flat_map(|word| word.rsplit_once(['#', '/']).map(|(_, number)| number));
        words.any(|word| word == number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track::samples::work;

    fn changes(commits: &[&str]) -> Changes {
        Changes { commits: commits.iter().map(|c| c.to_string()).collect(), ..Changes::default() }
    }

    #[test]
    fn drafts_survive_editing() {
        let draft = Draft { title: "Fix it".into(), body: "Why.\n\nCloses #5".into() };
        assert_eq!(Draft::parse(&draft.text()), Some(draft));
        assert_eq!(Draft::parse("# Fix it").unwrap().title, "Fix it");
        assert_eq!(Draft::parse(" \n\n"), None);
    }

    #[test]
    fn a_suggestion_uses_your_commits_or_the_projects_template() {
        let work = work("acme/tool", 5);
        let one = Draft::suggest(&work, &changes(&["Fix the crash"]), None);
        assert_eq!(one.title, "Fix the crash");
        assert_eq!(one.body, "## What changed\n\n- Fix the crash\n\nCloses #5");

        let many = Draft::suggest(&work, &changes(&["Add a test", "Fix it"]), Some("## Why\n"));
        assert_eq!((many.title.as_str(), many.body.as_str()), ("Issue 5", "## Why\n\nCloses #5"));
    }

    #[test]
    fn a_missing_link_to_the_issue_is_noticed() {
        let mentions = |body: &str| Draft { title: "x".into(), body: body.into() }.mentions(5);
        assert!(mentions("Closes #5."));
        assert!(mentions("Fixes https://github.com/acme/tool/issues/5"));
        assert!(!mentions("Closes #55"));
        assert!(!mentions("5 files"));
    }
}
