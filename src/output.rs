//! Plain text output, for use without the full-screen app.

use crate::rank::{Candidate, Lane};

/// Issues grouped by lane, one per line.
pub fn candidates(candidates: &[Candidate]) -> String {
    if candidates.is_empty() {
        return String::from("No unclaimed issues found.\n");
    }
    let mut text = String::new();
    for lane in Lane::ALL {
        let in_lane: Vec<&Candidate> = candidates.iter().filter(|c| c.lane == lane).collect();
        if in_lane.is_empty() {
            continue;
        }
        text.push_str(&format!("\n{}\n", lane.name()));
        for candidate in in_lane {
            text.push_str(&format!(
                "  {}  {}\n      {} · {} · {} · {}\n      {}\n",
                candidate.issue.key(),
                candidate.issue.title,
                candidate.project.language_name(),
                candidate.size.name(),
                candidate.claim.name(),
                candidate.project.merge_summary(),
                candidate.issue.url,
            ));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::issues::samples::{issue, now, project};

    #[test]
    fn issues_are_grouped_by_lane() {
        let mut small = issue("a/b", 1);
        small.labels = vec!["good first issue".into()];
        let found = [issue("a/b", 2), small]
            .into_iter()
            .filter_map(|issue| Candidate::new(issue, project("a/b"), now()))
            .collect::<Vec<_>>();

        let text = candidates(&found);

        let quick = text.find("Quick wins").unwrap();
        let deep = text.find("Deep dives").unwrap();
        assert!(quick < text.find("a/b#1").unwrap() && text.find("a/b#1").unwrap() < deep);
        assert!(text.contains("60% of outside PRs merged"));
    }

    #[test]
    fn an_empty_list_says_so() {
        assert_eq!(candidates(&[]), "No unclaimed issues found.\n");
    }
}
