//! Your settings, and where quarry keeps its files.

use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::Deserialize;

/// Read from `~/.config/quarry/config.toml`. Every setting is optional.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// GitHub topics the "For you" list is built from.
    pub topics: Vec<String>,
    pub min_stars: u32,
    /// Projects to always include, even if they rarely merge outside work.
    pub pins: Vec<String>,
    /// Projects to never show.
    pub blocks: Vec<String>,
    /// The Claude model that reviews issues, when AI is on.
    pub review_model: String,
    /// The Claude model that writes briefs, when AI is on.
    pub brief_model: String,
    /// Where projects are cloned.
    pub workspace: String,
}

impl Default for Config {
    fn default() -> Self {
        let topics = [
            "llm",
            "ai-agents",
            "mcp",
            "rag",
            "machine-learning",
            "developer-tools",
            "cli",
            "generative-ai",
        ];
        Self {
            topics: topics.map(String::from).to_vec(),
            min_stars: 1_000,
            pins: Vec::new(),
            blocks: Vec::new(),
            review_model: String::from("haiku"),
            brief_model: String::from("sonnet"),
            workspace: String::from("~/Projects/oss"),
        }
    }
}

impl Config {
    pub fn load() -> Result<Self> {
        let path = folder("XDG_CONFIG_HOME", ".config")?.join("config.toml");
        match fs::read_to_string(&path) {
            Ok(text) => {
                toml::from_str(&text).with_context(|| format!("mistake in {}", path.display()))
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error).with_context(|| format!("could not read {}", path.display())),
        }
    }

    pub fn workspace(&self) -> Result<PathBuf> {
        match self.workspace.strip_prefix("~/") {
            Some(rest) => Ok(home()?.join(rest)),
            None => Ok(PathBuf::from(&self.workspace)),
        }
    }
}

/// Where saved issues and tracked work live.
pub fn data_folder() -> Result<PathBuf> {
    folder("XDG_DATA_HOME", ".local/share")
}

/// `QUARRY_HOME` puts everything in one folder, which tests rely on.
fn folder(variable: &str, fallback: &str) -> Result<PathBuf> {
    if let Some(folder) = env::var_os("QUARRY_HOME") {
        return Ok(folder.into());
    }
    let base = match env::var_os(variable) {
        Some(base) => PathBuf::from(base),
        None => home()?.join(fallback),
    };
    Ok(base.join("quarry"))
}

fn home() -> Result<PathBuf> {
    env::var_os("HOME").map(PathBuf::from).context("HOME is not set")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_left_out_keep_their_defaults() {
        let config: Config = toml::from_str("min_stars = 200").unwrap();
        assert_eq!(config.min_stars, 200);
        assert_eq!(config.topics, Config::default().topics);
    }

    #[test]
    fn misspelled_settings_are_reported() {
        let error = toml::from_str::<Config>("min_star = 200").unwrap_err();
        assert!(error.to_string().contains("min_star"));
    }
}
