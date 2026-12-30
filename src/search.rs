//! Turns words such as `rust llm size:small` into GitHub project searches.

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Duration, Utc};

use crate::rank::Size;

/// What someone typed, understood.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Search {
    languages: Vec<&'static str>,
    topics: Vec<String>,
    pub size: Option<Size>,
    pub label: Option<String>,
    min_stars: Option<u32>,
}

/// What people type, and what GitHub calls that language.
const LANGUAGES: [(&str, &str); 42] = [
    ("bash", "Shell"),
    ("c", "C"),
    ("c#", "C#"),
    ("c++", "C++"),
    ("clojure", "Clojure"),
    ("cpp", "C++"),
    ("csharp", "C#"),
    ("css", "CSS"),
    ("cuda", "Cuda"),
    ("dart", "Dart"),
    ("elixir", "Elixir"),
    ("erlang", "Erlang"),
    ("f#", "F#"),
    ("go", "Go"),
    ("golang", "Go"),
    ("haskell", "Haskell"),
    ("html", "HTML"),
    ("java", "Java"),
    ("javascript", "JavaScript"),
    ("js", "JavaScript"),
    ("julia", "Julia"),
    ("jupyter", "Jupyter Notebook"),
    ("kotlin", "Kotlin"),
    ("lua", "Lua"),
    ("nim", "Nim"),
    ("nix", "Nix"),
    ("ocaml", "OCaml"),
    ("perl", "Perl"),
    ("php", "PHP"),
    ("py", "Python"),
    ("python", "Python"),
    ("r", "R"),
    ("rs", "Rust"),
    ("ruby", "Ruby"),
    ("rust", "Rust"),
    ("scala", "Scala"),
    ("shell", "Shell"),
    ("solidity", "Solidity"),
    ("swift", "Swift"),
    ("ts", "TypeScript"),
    ("typescript", "TypeScript"),
    ("zig", "Zig"),
];

/// Names whose GitHub topic is spelled differently.
const TOPICS: [(&str, &str); 14] = [
    ("agents", "ai-agents"),
    ("angular.js", "angularjs"),
    ("express.js", "express"),
    ("k8s", "kubernetes"),
    ("llms", "llm"),
    ("ml", "machine-learning"),
    ("next", "nextjs"),
    ("next.js", "nextjs"),
    ("node", "nodejs"),
    ("node.js", "nodejs"),
    ("rails", "ruby-on-rails"),
    ("react.js", "react"),
    ("tailwind", "tailwindcss"),
    ("vue.js", "vue"),
];

fn lookup(table: &[(&str, &'static str)], word: &str) -> Option<&'static str> {
    table.iter().find(|(typed, _)| *typed == word).map(|(_, name)| *name)
}

impl Search {
    pub fn parse(text: &str) -> Result<Self> {
        let mut search = Search::default();
        for word in text.to_lowercase().split_whitespace() {
            if let Some((filter, value)) = word.split_once(':') {
                search.add_filter(filter, value)?;
            } else if let Some(language) = lookup(&LANGUAGES, word) {
                search.languages.push(language);
            } else {
                search.topics.push(topic(word)?);
            }
        }
        if search.languages.is_empty() && search.topics.is_empty() {
            bail!("type a language, framework or topic, such as: rust llm");
        }
        Ok(search)
    }

    fn add_filter(&mut self, filter: &str, value: &str) -> Result<()> {
        match filter {
            "size" => {
                self.size = Some(match value {
                    "small" => Size::Small,
                    "medium" => Size::Medium,
                    "large" => Size::Large,
                    _ => bail!("size is small, medium or large, not {value:?}"),
                });
            }
            "stars" => {
                let stars = value.trim_start_matches('>').parse();
                self.min_stars = Some(stars.context("stars needs a number, such as stars:5000")?);
            }
            "label" if !value.is_empty() => self.label = Some(value.to_string()),
            _ => bail!("unknown filter {filter:?}; use size:, stars: or label:"),
        }
        Ok(())
    }

    /// GitHub searches to try in order: by topic, then by plain text for
    /// words nobody uses as a topic.
    pub fn queries(&self, default_stars: u32, now: DateTime<Utc>) -> Vec<String> {
        let mut base = active_projects(self.min_stars.unwrap_or(default_stars), now);
        for language in &self.languages {
            base.push_str(&format!(" language:\"{language}\""));
        }
        if self.topics.is_empty() {
            return vec![base];
        }
        let by_topic: String = self.topics.iter().map(|topic| format!(" topic:{topic}")).collect();
        let by_text = self.topics.join(" ");
        vec![format!("{base}{by_topic}"), format!("{by_text} {base}")]
    }
}

/// The part every search shares: alive, and not tiny.
pub fn active_projects(min_stars: u32, now: DateTime<Utc>) -> String {
    let month_ago = (now - Duration::days(30)).format("%Y-%m-%d");
    format!("stars:>={min_stars} pushed:>{month_ago} archived:false")
}

/// Only letters, digits and dashes, so typed text cannot change the search.
fn topic(word: &str) -> Result<String> {
    if let Some(known) = lookup(&TOPICS, word) {
        return Ok(known.to_string());
    }
    let topic: String = word
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    if topic.is_empty() {
        bail!("{word:?} is not something GitHub can search for");
    }
    Ok(topic)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::issues::samples::now;

    fn first_query(text: &str) -> String {
        Search::parse(text).unwrap().queries(1_000, now()).remove(0)
    }

    #[test]
    fn languages_and_topics_are_told_apart() {
        assert_eq!(
            first_query("Rust llm"),
            "stars:>=1000 pushed:>2026-11-30 archived:false language:\"Rust\" topic:llm"
        );
        assert!(first_query("golang").ends_with("language:\"Go\""));
        assert!(first_query("next.js").ends_with("topic:nextjs"));
        assert!(first_query("fastapi").ends_with("topic:fastapi"));
    }

    #[test]
    fn unknown_words_are_also_tried_as_text() {
        let queries = Search::parse("somenewthing").unwrap().queries(1_000, now());
        assert_eq!(queries.len(), 2);
        assert!(queries[1].starts_with("somenewthing "));
    }

    #[test]
    fn filters_are_understood() {
        let search = Search::parse("react size:small stars:5000 label:good-first-issue").unwrap();
        assert_eq!(search.size, Some(Size::Small));
        assert_eq!(search.label.as_deref(), Some("good-first-issue"));
        assert!(search.queries(1_000, now())[0].starts_with("stars:>=5000 "));
    }

    #[test]
    fn mistakes_are_explained() {
        let message = |text: &str| Search::parse(text).unwrap_err().to_string();
        assert!(message("").contains("such as: rust llm"));
        assert!(message("rust size:huge").contains("small, medium or large"));
        assert!(message("rust stars:many").contains("number"));
        assert!(message("rust user:someone").contains("unknown filter"));
    }

    #[test]
    fn typed_text_cannot_add_its_own_search_rules() {
        assert!(first_query("a\"b").ends_with("topic:a-b"));
    }
}
