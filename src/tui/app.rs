//! What the app shows, and how keys change it.
//!
//! Nothing here touches the terminal, the network or the database. A key
//! press changes the state and may return an `Action` for `mod.rs` to carry
//! out, which makes all of this testable with plain values.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::rank::{Candidate, Lane};
use crate::store::Feed;

/// A row of the left pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Section {
    ForYou,
    Lane(Lane),
    Search(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Sections,
    Issues,
}

/// What typing does right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// The first screen: choose whether AI review is on.
    Startup,
    Browse,
    /// Narrowing down the listed issues.
    Filter,
    /// Typing a new GitHub search.
    Find(String),
    Help,
}

/// Something `mod.rs` has to do, because it reaches outside the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Quit,
    /// The AI choice was made; start fetching.
    Begin,
    SwitchAi(bool),
    /// Fetch "For you" again.
    Refresh,
    /// Run a GitHub search.
    Find(String),
    RemoveSearch(String),
    Open(String),
    Skip {
        repo: String,
        number: u32,
    },
    Pin(String),
    Unpin(String),
    Block(String),
}

/// Issues in one list, and whether more are on the way.
#[derive(Debug, Clone, Default)]
pub struct List {
    pub feed: Option<Feed>,
    pub loading: Option<Progress>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
}

#[derive(Debug, Clone)]
pub struct App {
    pub now: DateTime<Utc>,
    pub for_you: List,
    pub searches: Vec<(String, List)>,
    pub pins: BTreeSet<String>,
    pub ai: bool,
    /// How many issues Claude has reviewed, while it is busy.
    pub reviewing: Option<Progress>,
    pub section: usize,
    pub focus: Pane,
    pub mode: Mode,
    pub filter: String,
    pub cursor: usize,
    /// Key of the issue whose details are open.
    pub expanded: Option<String>,
    /// A short message, shown until the next key.
    pub status: Option<String>,
}

impl List {
    pub fn saved(feed: Option<Feed>) -> Self {
        Self { feed, ..Self::default() }
    }

    fn candidates(&self) -> &[Candidate] {
        self.feed.as_ref().map_or(&[], |feed| &feed.candidates)
    }

    fn retain(&mut self, keep: impl Fn(&Candidate) -> bool) {
        if let Some(feed) = &mut self.feed {
            feed.candidates.retain(keep);
        }
    }
}

impl App {
    pub fn new(now: DateTime<Utc>, for_you: List, searches: Vec<(String, List)>) -> Self {
        Self {
            now,
            for_you,
            searches,
            pins: BTreeSet::new(),
            ai: false,
            reviewing: None,
            section: 0,
            focus: Pane::Issues,
            mode: Mode::Browse,
            filter: String::new(),
            cursor: 0,
            expanded: None,
            status: None,
        }
    }

    pub fn sections(&self) -> Vec<Section> {
        let mut sections = vec![Section::ForYou];
        sections.extend(Lane::ALL.map(Section::Lane));
        sections.extend(self.searches.iter().map(|(name, _)| Section::Search(name.clone())));
        sections
    }

    pub fn current(&self) -> Section {
        self.sections().into_iter().nth(self.section).unwrap_or(Section::ForYou)
    }

    /// The list a section shows. Lanes are parts of "For you".
    pub fn list(&self, section: &Section) -> &List {
        match section {
            Section::ForYou | Section::Lane(_) => &self.for_you,
            Section::Search(name) => self
                .searches
                .iter()
                .find(|(other, _)| other == name)
                .map_or(&self.for_you, |(_, list)| list),
        }
    }

    pub fn list_mut(&mut self, search: Option<&str>) -> Option<&mut List> {
        match search {
            None => Some(&mut self.for_you),
            Some(name) => {
                self.searches.iter_mut().find(|(other, _)| other == name).map(|(_, list)| list)
            }
        }
    }

    pub fn count(&self, section: &Section) -> usize {
        self.in_section(section).count()
    }

    fn in_section(&self, section: &Section) -> impl Iterator<Item = &Candidate> {
        let lane = match section {
            Section::Lane(lane) => Some(*lane),
            _ => None,
        };
        let candidates = self.list(section).candidates().iter();
        candidates.filter(move |candidate| lane.is_none_or(|lane| candidate.lane == lane))
    }

    /// The issues on screen, in order: by lane, best first, filter applied.
    pub fn visible(&self) -> Vec<&Candidate> {
        let words: Vec<String> =
            self.filter.to_lowercase().split_whitespace().map(String::from).collect();
        let section = self.current();
        let mut matching: Vec<&Candidate> = self
            .in_section(&section)
            .filter(|candidate| {
                let text = format!(
                    "{} {} {} {}",
                    candidate.issue.key(),
                    candidate.issue.title,
                    candidate.project.language_name(),
                    candidate.issue.labels.join(" ")
                )
                .to_lowercase();
                words.iter().all(|word| text.contains(word))
            })
            .collect();
        // By lane, then best first. Equal scores keep their order.
        matching.sort_by_key(|c| (Lane::ALL.iter().position(|lane| *lane == c.lane), -c.score));
        matching
    }

    pub fn selected(&self) -> Option<&Candidate> {
        self.visible().get(self.cursor).copied()
    }

    /// Adds a search, or shows it again if it is already there.
    /// Returns whether it is new.
    pub fn show_search(&mut self, name: &str) -> bool {
        let is_new = !self.searches.iter().any(|(other, _)| other == name);
        if is_new {
            self.searches.push((name.to_string(), List::default()));
        }
        let wanted = Section::Search(name.to_string());
        if let Some(position) = self.sections().iter().position(|section| *section == wanted) {
            self.go_to(position);
        }
        self.focus = Pane::Issues;
        is_new
    }

    fn go_to(&mut self, section: usize) {
        self.section = section.min(self.sections().len() - 1);
        self.cursor = 0;
        self.expanded = None;
        self.filter.clear();
    }

    /// Keeps the cursor on a row after issues came or went.
    pub fn clamp_cursor(&mut self) {
        self.cursor = self.cursor.min(self.visible().len().saturating_sub(1));
    }

    fn remove_issues(&mut self, gone: impl Fn(&Candidate) -> bool) {
        self.for_you.retain(|candidate| !gone(candidate));
        for (_, list) in &mut self.searches {
            list.retain(|candidate| !gone(candidate));
        }
        self.clamp_cursor();
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Option<Action> {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return (key.code == KeyCode::Char('c')).then_some(Action::Quit);
        }
        self.status = None;
        match self.mode.clone() {
            Mode::Startup => self.startup_key(key.code),
            Mode::Browse => self.browse_key(key.code),
            Mode::Filter => {
                self.filter_key(key.code);
                None
            }
            Mode::Find(text) => self.find_key(key.code, text),
            Mode::Help => {
                self.mode = Mode::Browse;
                None
            }
        }
    }

    fn startup_key(&mut self, key: KeyCode) -> Option<Action> {
        match key {
            KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::Char('h' | 'l' | ' ') => {
                self.ai = !self.ai;
                None
            }
            KeyCode::Enter => {
                self.mode = Mode::Browse;
                Some(Action::Begin)
            }
            KeyCode::Esc | KeyCode::Char('q') => Some(Action::Quit),
            _ => None,
        }
    }

    fn browse_key(&mut self, key: KeyCode) -> Option<Action> {
        match key {
            KeyCode::Char('q') => return Some(Action::Quit),
            KeyCode::Esc if !self.filter.is_empty() => {
                self.filter.clear();
                self.clamp_cursor();
            }
            KeyCode::Esc => return Some(Action::Quit),
            KeyCode::Down | KeyCode::Char('j') => self.move_by(1),
            KeyCode::Up | KeyCode::Char('k') => self.move_by(-1),
            KeyCode::Home | KeyCode::Char('g') => self.move_by(isize::MIN),
            KeyCode::End | KeyCode::Char('G') => self.move_by(isize::MAX),
            KeyCode::Left | KeyCode::Char('h') => self.focus = Pane::Sections,
            KeyCode::Right | KeyCode::Char('l') => self.focus = Pane::Issues,
            KeyCode::Tab => {
                self.focus = match self.focus {
                    Pane::Sections => Pane::Issues,
                    Pane::Issues => Pane::Sections,
                };
            }
            KeyCode::Char('/') => {
                self.mode = Mode::Filter;
                self.focus = Pane::Issues;
            }
            KeyCode::Char('f') => self.mode = Mode::Find(String::new()),
            KeyCode::Char('?') => self.mode = Mode::Help,
            KeyCode::Char('r') => return self.refresh(),
            KeyCode::Char('a') => {
                self.ai = !self.ai;
                let state = if self.ai { "on" } else { "off: Claude will not be used" };
                self.status = Some(format!("AI review is {state}"));
                return Some(Action::SwitchAi(self.ai));
            }
            KeyCode::Enter if self.focus == Pane::Sections => self.focus = Pane::Issues,
            KeyCode::Delete | KeyCode::Char('d') if self.focus == Pane::Sections => {
                return self.remove_search();
            }
            _ if self.focus == Pane::Issues => return self.issue_key(key),
            _ => {}
        }
        None
    }

    /// Keys that act on the selected issue.
    fn issue_key(&mut self, key: KeyCode) -> Option<Action> {
        let selected = self.selected()?;
        let issue_key = selected.issue.key();
        let repo = selected.issue.repo.clone();
        let number = selected.issue.number;
        match key {
            KeyCode::Char('e' | ' ') | KeyCode::Enter => {
                let is_open = self.expanded.as_ref() == Some(&issue_key);
                self.expanded = (!is_open).then_some(issue_key);
                None
            }
            KeyCode::Char('o') => Some(Action::Open(selected.issue.url.clone())),
            KeyCode::Char('s') => {
                self.remove_issues(|c| c.issue.repo == repo && c.issue.number == number);
                self.status = Some(format!("Skipped {issue_key}"));
                Some(Action::Skip { repo, number })
            }
            KeyCode::Char('p') => {
                if self.pins.remove(&repo) {
                    self.status = Some(format!("Unpinned {repo}"));
                    Some(Action::Unpin(repo))
                } else {
                    self.pins.insert(repo.clone());
                    self.status = Some(format!("Pinned {repo}: always checked for issues"));
                    Some(Action::Pin(repo))
                }
            }
            KeyCode::Char('x') => {
                self.remove_issues(|c| c.issue.repo == repo);
                self.status = Some(format!("Blocked {repo}; undo with: quarry unblock {repo}"));
                Some(Action::Block(repo))
            }
            _ => None,
        }
    }

    fn move_by(&mut self, steps: isize) {
        match self.focus {
            Pane::Sections => self.go_to(self.section.saturating_add_signed(steps)),
            Pane::Issues => {
                self.cursor = self.cursor.saturating_add_signed(steps);
                self.clamp_cursor();
            }
        }
    }

    fn refresh(&mut self) -> Option<Action> {
        let section = self.current();
        if self.list(&section).loading.is_some() {
            self.status = Some(String::from("Already looking"));
            return None;
        }
        Some(match section {
            Section::Search(name) => Action::Find(name),
            Section::ForYou | Section::Lane(_) => Action::Refresh,
        })
    }

    fn remove_search(&mut self) -> Option<Action> {
        let Section::Search(name) = self.current() else {
            return None;
        };
        self.searches.retain(|(other, _)| *other != name);
        self.go_to(self.section);
        Some(Action::RemoveSearch(name))
    }

    fn filter_key(&mut self, key: KeyCode) {
        match key {
            KeyCode::Esc => {
                self.filter.clear();
                self.mode = Mode::Browse;
            }
            KeyCode::Enter => self.mode = Mode::Browse,
            KeyCode::Down => self.move_by(1),
            KeyCode::Up => self.move_by(-1),
            KeyCode::Backspace => {
                self.filter.pop();
                self.cursor = 0;
            }
            KeyCode::Char(typed) => {
                self.filter.push(typed);
                self.cursor = 0;
            }
            _ => {}
        }
        self.clamp_cursor();
    }

    fn find_key(&mut self, key: KeyCode, mut text: String) -> Option<Action> {
        match key {
            KeyCode::Esc => {
                self.mode = Mode::Browse;
                return None;
            }
            KeyCode::Enter => {
                self.mode = Mode::Browse;
                let words = text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
                return (!words.is_empty()).then_some(Action::Find(words));
            }
            KeyCode::Backspace => {
                text.pop();
            }
            KeyCode::Char(typed) => text.push(typed),
            _ => {}
        }
        self.mode = Mode::Find(text);
        None
    }
}

#[cfg(test)]
pub mod samples {
    use super::*;
    use crate::issues::samples::{issue, now, project};

    /// Two quick wins and two deep dives from three projects.
    pub fn app() -> App {
        let small = |repo: &str, number: u32, title: &str| {
            let mut issue = issue(repo, number);
            issue.title = title.into();
            issue.labels = vec!["good first issue".into()];
            Candidate::new(issue, project(repo), now()).unwrap()
        };
        let medium = |repo: &str, number: u32, title: &str, language: &str| {
            let mut issue = issue(repo, number);
            issue.title = title.into();
            let mut project = project(repo);
            project.language = Some(language.into());
            Candidate::new(issue, project, now()).unwrap()
        };
        let feed = Feed {
            fetched_at: now(),
            candidates: vec![
                medium("acme/cache", 30, "Rework the cache layer", "Python"),
                small("acme/tool", 1, "Fix the streaming timeout"),
                medium("acme/tool", 7, "Retry failed uploads", "Rust"),
                small("other/kit", 12, "Handle an empty config"),
            ],
        };
        App::new(now(), List::saved(Some(feed)), vec![])
    }

    pub fn press(app: &mut App, keys: &str) -> Vec<Action> {
        keys.chars()
            .filter_map(|c| {
                let code = match c {
                    '\n' => KeyCode::Enter,
                    '\u{1b}' => KeyCode::Esc,
                    '<' => KeyCode::Left,
                    '>' => KeyCode::Right,
                    c => KeyCode::Char(c),
                };
                app.handle_key(KeyEvent::from(code))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::samples::{app, press};
    use super::*;

    fn titles(app: &App) -> Vec<&str> {
        app.visible().iter().map(|c| c.issue.title.as_str()).collect()
    }

    #[test]
    fn issues_are_ordered_by_lane() {
        assert_eq!(
            titles(&app()),
            [
                "Fix the streaming timeout",
                "Handle an empty config",
                "Rework the cache layer",
                "Retry failed uploads",
            ]
        );
    }

    #[test]
    fn filtering_matches_every_word_anywhere() {
        let mut app = app();
        press(&mut app, "/python cache");
        assert_eq!(titles(&app), ["Rework the cache layer"]);

        press(&mut app, "\u{1b}");
        assert_eq!(app.visible().len(), 4);
    }

    #[test]
    fn letters_typed_into_a_filter_are_not_commands() {
        let mut app = app();
        assert_eq!(press(&mut app, "/qxs"), []);
        assert_eq!(app.filter, "qxs");
    }

    #[test]
    fn the_left_pane_switches_lists() {
        let mut app = app();
        press(&mut app, "<j");
        assert_eq!(app.current(), Section::Lane(Lane::QuickWin));
        assert_eq!(app.visible().len(), 2);
        press(&mut app, "G");
        assert_eq!(app.current(), Section::Lane(Lane::DeepDive));
        press(&mut app, "g");
        assert_eq!(app.current(), Section::ForYou);
    }

    #[test]
    fn skipping_removes_one_issue_and_blocking_a_whole_project() {
        let mut app = app();
        assert_eq!(press(&mut app, "s"), [Action::Skip { repo: "acme/tool".into(), number: 1 }]);
        assert_eq!(app.visible().len(), 3);

        press(&mut app, "G");
        assert_eq!(press(&mut app, "x"), [Action::Block("acme/tool".into())]);
        assert_eq!(titles(&app), ["Handle an empty config", "Rework the cache layer"]);
        assert_eq!(app.cursor, 1, "the cursor stays on a row");
    }

    #[test]
    fn pinning_twice_unpins() {
        let mut app = app();
        assert_eq!(
            press(&mut app, "pp"),
            [Action::Pin("acme/tool".into()), Action::Unpin("acme/tool".into())]
        );
    }

    #[test]
    fn a_search_is_tidied_and_can_be_cancelled() {
        let mut app = app();
        assert_eq!(press(&mut app, "f  Rust   LLM \n"), [Action::Find("rust llm".into())]);
        assert_eq!(press(&mut app, "frust\u{1b}"), []);
        assert_eq!(press(&mut app, "f\n"), []);
    }

    #[test]
    fn searches_can_be_reopened_and_removed() {
        let mut app = app();
        assert!(app.show_search("rust llm"));
        assert!(!app.show_search("rust llm"));
        assert_eq!(app.current(), Section::Search("rust llm".into()));

        assert_eq!(press(&mut app, "<d"), [Action::RemoveSearch("rust llm".into())]);
        assert_eq!(app.current(), Section::Lane(Lane::DeepDive));
    }

    #[test]
    fn the_ai_choice_comes_before_anything_else() {
        let mut app = app();
        app.mode = Mode::Startup;
        assert_eq!(press(&mut app, "rfs"), [], "nothing can be fetched yet");
        assert!(!app.ai);

        assert_eq!(press(&mut app, ">\n"), [Action::Begin]);
        assert!(app.ai);
        assert_eq!(press(&mut app, "a"), [Action::SwitchAi(false)]);
    }

    #[test]
    fn an_empty_list_ignores_issue_keys() {
        let mut app = App::new(crate::issues::samples::now(), List::default(), vec![]);
        assert_eq!(press(&mut app, "jkespxo\n"), []);
    }
}
