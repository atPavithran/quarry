//! What the app shows, and how keys change it.
//!
//! Nothing here touches the terminal, the network or the database. A key
//! press changes the state and may return an `Action` for `mod.rs` to carry
//! out, which makes all of this testable with plain values.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::rank::{Candidate, Claim, Lane};
use crate::store::{Feed, SavedNews};
use crate::track::{Changes, Stage, Step, Work};

use super::text::wrap_document;

/// Shown while GitHub is asked for news.
pub const CHECKING: &str = "Asking GitHub";

/// A row of the left pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Section {
    ForYou,
    Lane(Lane),
    Work,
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
    /// Typing or pasting a link to an issue.
    Add(String),
    /// Waiting for a yes or no before doing something that is hard to undo.
    Confirm {
        question: String,
        action: Action,
        /// What to show afterwards.
        back: Box<Mode>,
    },
    /// One issue from My work, by its key.
    Page(String),
    /// Reading a brief or handoff of the issue with this key.
    Read {
        key: String,
        what: Reading,
        lines: Vec<String>,
        scroll: usize,
    },
    Help,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    Brief,
    Handoff,
    PullRequest,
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
    /// Fork, clone and branch for the issue with this key.
    Start(String),
    /// Keep the issue behind this link in My work.
    Add(String),
    /// Fork, clone and branch for an issue in My work.
    SetUp(String),
    /// Have Claude write the full brief.
    WriteBrief(String),
    /// Look at the issue's folder and mark its news as read.
    Inspect(String),
    /// Write the handoff and show it.
    HandOff(String),
    /// Open Claude Code with the handoff.
    OpenClaude(String),
    /// Show the pull request text before anything is sent.
    Draft(String),
    /// Change the pull request text in your editor.
    EditDraft(String),
    /// Push and open the pull request.
    Raise(String),
    /// Push new commits to the open pull request.
    Push(String),
    /// Delete the local copy of a merged issue.
    CleanUp(String),
    /// Open a terminal in the issue's folder.
    OpenShell(String),
    /// Ask GitHub what is new in My work.
    Check,
    /// The news about this issue has been read.
    Seen(String),
    /// Stop tracking an issue. Its folder stays.
    Drop(String),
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
    /// Columns of the terminal, for wrapping long text.
    pub width: u16,
    pub for_you: List,
    pub searches: Vec<(String, List)>,
    pub work: Vec<Work>,
    /// What happened to started issues, newest first.
    pub news: Vec<SavedNews>,
    /// The selected comment on an issue's page. 0 is the top of the page.
    pub entry: usize,
    /// What was found in the folders of opened issues.
    pub changes: BTreeMap<String, Changes>,
    pub pins: BTreeSet<String>,
    /// Where projects are cloned, for showing.
    pub workspace: String,
    /// Slow work on one issue, such as cloning it.
    pub busy: Option<String>,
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
            width: 100,
            for_you,
            searches,
            work: Vec::new(),
            news: Vec::new(),
            entry: 0,
            changes: BTreeMap::new(),
            pins: BTreeSet::new(),
            workspace: String::new(),
            busy: None,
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
        sections.push(Section::Work);
        sections.extend(self.searches.iter().map(|(name, _)| Section::Search(name.clone())));
        sections
    }

    pub fn current(&self) -> Section {
        self.sections().into_iter().nth(self.section).unwrap_or(Section::ForYou)
    }

    /// The list a section shows. Lanes are parts of "For you".
    pub fn list(&self, section: &Section) -> &List {
        match section {
            Section::ForYou | Section::Lane(_) | Section::Work => &self.for_you,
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
        match section {
            Section::Work => self.work.len(),
            _ => self.in_section(section).count(),
        }
    }

    fn in_section(&self, section: &Section) -> impl Iterator<Item = &Candidate> {
        let lane = match section {
            Section::Lane(lane) => Some(*lane),
            _ => None,
        };
        let candidates = self.list(section).candidates().iter();
        let is_work = *section == Section::Work;
        candidates
            .filter(move |candidate| !is_work && lane.is_none_or(|lane| candidate.lane == lane))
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

    /// Started issues on screen, when that list is open.
    pub fn visible_work(&self) -> Vec<&Work> {
        if self.current() != Section::Work {
            return Vec::new();
        }
        let filter = self.filter.to_lowercase();
        let mut work: Vec<&Work> = self
            .work
            .iter()
            .filter(|work| {
                let text = format!("{} {}", work.key(), work.candidate.issue.title);
                text.to_lowercase().contains(filter.trim())
            })
            .collect();
        work.sort_by_key(|work| work.stage);
        work
    }

    pub fn unseen(&self) -> usize {
        self.news.iter().filter(|news| !news.seen).count()
    }

    /// How many rows the right pane has.
    pub fn row_count(&self) -> usize {
        match self.current() {
            Section::Work => self.visible_work().len(),
            _ => self.visible().len(),
        }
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

    /// Opens My work with the cursor on one issue.
    pub fn show_work(&mut self, issue_key: &str) {
        if let Some(position) = self.sections().iter().position(|s| *s == Section::Work) {
            self.go_to(position);
        }
        self.focus = Pane::Issues;
        self.cursor =
            self.visible_work().iter().position(|work| work.key() == issue_key).unwrap_or(0);
    }

    fn go_to(&mut self, section: usize) {
        self.section = section.min(self.sections().len() - 1);
        self.cursor = 0;
        self.expanded = None;
        self.filter.clear();
    }

    /// Keeps the cursor on a row after issues came or went.
    pub fn clamp_cursor(&mut self) {
        self.cursor = self.cursor.min(self.row_count().saturating_sub(1));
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
            Mode::Find(text) => {
                let text = self.typed(key.code, text, Mode::Find)?;
                let words = text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
                (!words.is_empty()).then_some(Action::Find(words))
            }
            Mode::Add(text) => {
                let text = self.typed(key.code, text, Mode::Add)?;
                (!text.trim().is_empty()).then_some(Action::Add(text))
            }
            Mode::Confirm { action, back, .. } => {
                self.mode = *back;
                matches!(key.code, KeyCode::Char('y' | 'Y')).then_some(action)
            }
            Mode::Page(issue_key) => self.page_key(key.code, &issue_key),
            Mode::Read { key: issue_key, what, lines, scroll } => {
                self.read_key(key.code, issue_key, what, lines, scroll)
            }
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
            KeyCode::Char('n') => self.mode = Mode::Add(String::new()),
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
            _ if self.focus == Pane::Sections => {}
            _ if self.current() == Section::Work => return self.work_key(key),
            _ => return self.issue_key(key),
        }
        None
    }

    /// Opens a long text of the issue with this key.
    pub fn read(&mut self, key: String, what: Reading, text: &str) {
        let lines = wrap_document(text, self.width.saturating_sub(12).into());
        self.mode = Mode::Read { key, what, lines, scroll: 0 };
    }

    fn read_key(
        &mut self,
        key: KeyCode,
        issue_key: String,
        what: Reading,
        lines: Vec<String>,
        scroll: usize,
    ) -> Option<Action> {
        const PAGE: usize = 15;
        let scroll = match key {
            KeyCode::Down | KeyCode::Char('j') => scroll + 1,
            KeyCode::Up | KeyCode::Char('k') => scroll.saturating_sub(1),
            KeyCode::PageDown | KeyCode::Char(' ') => scroll + PAGE,
            KeyCode::PageUp => scroll.saturating_sub(PAGE),
            KeyCode::Home | KeyCode::Char('g') => 0,
            KeyCode::Enter if what == Reading::Handoff => {
                self.mode = Mode::Page(issue_key.clone());
                return Some(Action::OpenClaude(issue_key));
            }
            KeyCode::Enter if what == Reading::PullRequest => {
                self.ask_to_raise(&issue_key);
                return None;
            }
            KeyCode::Char('e') if what == Reading::PullRequest => {
                return Some(Action::EditDraft(issue_key));
            }
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => {
                self.mode = Mode::Page(issue_key);
                return None;
            }
            KeyCode::Char('o') => {
                return self.find_work(&issue_key).map(|work| Action::Open(work.url()));
            }
            _ => scroll,
        };
        let scroll = scroll.min(lines.len().saturating_sub(PAGE));
        self.mode = Mode::Read { key: issue_key, what, lines, scroll };
        None
    }

    pub fn find_work(&self, key: &str) -> Option<&Work> {
        self.work.iter().find(|work| work.key() == key)
    }

    /// Keys in the list of My work.
    fn work_key(&mut self, key: KeyCode) -> Option<Action> {
        let issue_key = self.visible_work().get(self.cursor)?.key();
        match key {
            KeyCode::Enter => {
                self.entry = 0;
                self.mode = Mode::Page(issue_key.clone());
                Some(Action::Inspect(issue_key))
            }
            KeyCode::Char('e' | ' ') => {
                self.toggle_details(issue_key.clone());
                self.expanded.is_some().then_some(Action::Seen(issue_key))
            }
            _ => self.act_on_work(key, &issue_key),
        }
    }

    /// Keys on the page of one issue.
    fn page_key(&mut self, key: KeyCode, issue_key: &str) -> Option<Action> {
        match key {
            KeyCode::Esc | KeyCode::Left | KeyCode::Char('q' | 'h') => {
                self.mode = Mode::Browse;
                None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let last = self.find_work(issue_key)?.feedback.entries.len();
                self.entry = (self.entry + 1).min(last);
                None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.entry = self.entry.saturating_sub(1);
                None
            }
            KeyCode::Char('o') if self.entry > 0 => {
                let entries = &self.find_work(issue_key)?.feedback.entries;
                entries.get(self.entry - 1).map(|entry| Action::Open(entry.url.clone()))
            }
            KeyCode::Char('r') => {
                self.status = Some(String::from(CHECKING));
                Some(Action::Check)
            }
            KeyCode::Enter => {
                match self.find_work(issue_key)?.next_step(self.changes.get(issue_key)) {
                    Step::SetUp => self.ask_to_set_up(issue_key),
                    Step::HandOff | Step::Address => Some(Action::HandOff(issue_key.to_string())),
                    Step::Raise | Step::Push => self.pull_request_key(issue_key),
                    Step::CleanUp => self.ask_to_clean_up(issue_key),
                    Step::Wait => None,
                }
            }
            KeyCode::Char('p') if self.find_work(issue_key)?.is_set_up() => {
                self.pull_request_key(issue_key)
            }
            _ => self.act_on_work(key, issue_key),
        }
    }

    /// Opens a pull request, or updates the one there is.
    fn pull_request_key(&mut self, issue_key: &str) -> Option<Action> {
        let Some(changes) = self.changes.get(issue_key) else {
            self.status = Some(String::from("Still looking at the folder"));
            return None;
        };
        let (unpushed, has_commits) = (changes.unpushed, !changes.commits.is_empty());
        match self.find_work(issue_key)?.pull_request {
            Some(number) if unpushed > 0 => {
                let question = format!("Push your new commits to pull request #{number}?");
                self.ask_unless_busy(question, Action::Push(issue_key.to_string()));
            }
            Some(_) => self.status = Some(String::from("Everything is pushed already")),
            None if has_commits => return Some(Action::Draft(issue_key.to_string())),
            None => self.status = Some(String::from("Nothing is committed yet")),
        }
        None
    }

    fn ask_to_raise(&mut self, issue_key: &str) {
        let Some(work) = self.find_work(issue_key) else {
            return;
        };
        let left_out = match self.changes.get(issue_key).map_or(0, |changes| changes.files.len()) {
            0 => String::new(),
            1 => String::from(" One file is not committed and stays here."),
            count => format!(" {count} files are not committed and stay here."),
        };
        let question = format!(
            "Push your branch and open this pull request on {}? Everyone can see it.{left_out}",
            work.candidate.issue.repo
        );
        self.ask_unless_busy(question, Action::Raise(issue_key.to_string()));
        if let Mode::Confirm { back, .. } = &mut self.mode {
            **back = Mode::Page(issue_key.to_string());
        }
    }

    fn ask_to_clean_up(&mut self, issue_key: &str) -> Option<Action> {
        let folder = self.find_work(issue_key)?.folder.display().to_string();
        let question = format!(
            "Delete {folder}, with ignored files such as build output or .env? \
             The issue stays in My work."
        );
        self.ask_unless_busy(question, Action::CleanUp(issue_key.to_string()));
        None
    }

    fn ask_to_set_up(&mut self, issue_key: &str) -> Option<Action> {
        let candidate = &self.find_work(issue_key)?.candidate;
        let warning = match candidate.claim {
            Claim::Taken => " Someone seems to be working on it already.",
            _ => "",
        };
        let question = format!(
            "Fork {} and set up #{} in {}?{warning}",
            candidate.issue.repo, candidate.issue.number, self.workspace
        );
        self.ask_unless_busy(question, Action::SetUp(issue_key.to_string()));
        None
    }

    /// Keys that do the same in the list and on the page.
    fn act_on_work(&mut self, key: KeyCode, issue_key: &str) -> Option<Action> {
        let work = self.find_work(issue_key)?;
        let is_set_up = work.is_set_up();
        let issue_key = issue_key.to_string();
        match key {
            KeyCode::Char('o') => Some(Action::Open(work.url())),
            KeyCode::Char('i') => Some(Action::Open(work.candidate.issue.url.clone())),
            KeyCode::Char('d') => {
                let folder = if is_set_up { " Its folder stays." } else { "" };
                self.mode = Mode::Confirm {
                    question: format!("Remove {issue_key} from My work?{folder}"),
                    action: Action::Drop(issue_key),
                    back: Box::new(Mode::Browse),
                };
                None
            }
            KeyCode::Char('c' | 'v' | 't' | 'b' | 'p') if !is_set_up => {
                let advice = match work.stage {
                    Stage::Saved => "Press enter to set it up first",
                    _ => "It has no folder on this computer",
                };
                self.status = Some(String::from(advice));
                None
            }
            KeyCode::Char('c') => Some(Action::HandOff(issue_key)),
            KeyCode::Char('t') => Some(Action::OpenShell(issue_key)),
            KeyCode::Char('v') => {
                let brief = work.brief.clone();
                self.read(issue_key, Reading::Brief, &brief);
                None
            }
            KeyCode::Char('b') if !self.ai => {
                self.status = Some(String::from("AI is off; press a in a list to turn it on"));
                None
            }
            KeyCode::Char('b') => Some(Action::WriteBrief(issue_key)),
            _ => None,
        }
    }

    /// Keys that act on the selected issue.
    fn issue_key(&mut self, key: KeyCode) -> Option<Action> {
        let selected = self.selected()?;
        let issue_key = selected.issue.key();
        let repo = selected.issue.repo.clone();
        let number = selected.issue.number;
        match key {
            KeyCode::Enter => {
                let question = format!("Fork {repo} and set up #{number} in {}?", self.workspace);
                self.ask_unless_busy(question, Action::Start(issue_key));
                None
            }
            KeyCode::Char('e' | ' ') => {
                self.toggle_details(issue_key);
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

    fn ask_unless_busy(&mut self, question: String, action: Action) {
        if self.busy.is_some() {
            self.status = Some(String::from("Still busy with the last one"));
        } else {
            let back = Box::new(self.mode.clone());
            self.mode = Mode::Confirm { question, action, back };
        }
    }

    fn toggle_details(&mut self, issue_key: String) {
        let is_open = self.expanded.as_ref() == Some(&issue_key);
        self.expanded = (!is_open).then_some(issue_key);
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
            Section::ForYou | Section::Lane(_) | Section::Work => Action::Refresh,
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

    /// Edits a line of text. Returns it once enter is pressed.
    fn typed(
        &mut self,
        key: KeyCode,
        mut text: String,
        mode: fn(String) -> Mode,
    ) -> Option<String> {
        match key {
            KeyCode::Esc => {
                self.mode = Mode::Browse;
                return None;
            }
            KeyCode::Enter => {
                self.mode = Mode::Browse;
                return Some(text);
            }
            KeyCode::Backspace => {
                text.pop();
            }
            KeyCode::Char(typed) => text.push(typed),
            _ => {}
        }
        self.mode = mode(text);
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
        assert_eq!(app.current(), Section::Work);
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
        assert_eq!(app.current(), Section::Work);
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
    fn starting_asks_first() {
        let mut app = app();
        assert_eq!(press(&mut app, "\nn"), [], "anything but y cancels");
        assert_eq!(press(&mut app, "\ny"), [Action::Start("acme/tool#1".into())]);

        app.busy = Some("cloning".into());
        assert_eq!(press(&mut app, "\ny"), []);
    }

    #[test]
    fn started_issues_can_be_read_and_dropped() {
        let mut app = app();
        app.work = vec![crate::track::samples::work("acme/tool", 5)];
        press(&mut app, "<jjjj>");
        assert_eq!(app.current(), Section::Work);
        assert_eq!(app.row_count(), 1);

        assert_eq!(press(&mut app, "e"), [Action::Seen("acme/tool#5".into())]);
        assert_eq!(press(&mut app, "e"), []);
        assert_eq!(press(&mut app, "b"), [], "AI is off");
        app.ai = true;
        assert_eq!(press(&mut app, "b"), [Action::WriteBrief("acme/tool#5".into())]);
        assert_eq!(press(&mut app, "dy"), [Action::Drop("acme/tool#5".into())]);
    }

    #[test]
    fn a_page_leads_to_the_brief_and_the_handoff() {
        let key = || String::from("acme/tool#5");
        let mut app = app();
        app.work = vec![crate::track::samples::work("acme/tool", 5)];
        app.show_work(&key());

        assert_eq!(press(&mut app, "\n"), [Action::Inspect(key())]);
        press(&mut app, "v");
        assert!(matches!(&app.mode, Mode::Read { lines, .. } if lines[0] == "# A brief"));
        assert_eq!(press(&mut app, "\n"), [], "enter closes a brief");
        assert_eq!(app.mode, Mode::Page(key()));

        assert_eq!(press(&mut app, "\n"), [Action::HandOff(key())]);
        app.read(key(), Reading::Handoff, "# Handoff");
        assert_eq!(press(&mut app, "\n"), [Action::OpenClaude(key())]);
        assert_eq!(press(&mut app, "t"), [Action::OpenShell(key())]);

        press(&mut app, "dn");
        assert_eq!(app.mode, Mode::Browse);
    }

    #[test]
    fn a_pull_request_is_shown_and_confirmed_before_it_is_sent() {
        let key = || String::from("acme/tool#5");
        let mut app = app();
        app.work = vec![crate::track::samples::work("acme/tool", 5)];
        app.show_work(&key());
        press(&mut app, "\n");
        assert_eq!(press(&mut app, "p"), [], "the folder was not looked at yet");
        app.changes.insert(key(), Changes::default());
        assert_eq!(press(&mut app, "p"), [], "nothing is committed");

        let commits = vec![String::from("Fix")];
        app.changes.insert(key(), Changes { commits, unpushed: 1, ..Changes::default() });
        assert_eq!(press(&mut app, "\n"), [Action::Draft(key())]);
        app.read(key(), Reading::PullRequest, "Fix");
        assert_eq!(press(&mut app, "e"), [Action::EditDraft(key())]);
        assert_eq!(press(&mut app, "\nn"), []);
        app.read(key(), Reading::PullRequest, "Fix");
        assert_eq!(press(&mut app, "\ny"), [Action::Raise(key())]);

        app.work[0].raised(9);
        assert_eq!(press(&mut app, "\nn"), []);
        assert_eq!(press(&mut app, "\ny"), [Action::Push(key())]);
    }

    #[test]
    fn a_comment_opens_at_its_own_link() {
        let mut app = app();
        let mut work = crate::track::samples::work("acme/tool", 5);
        work.raised(9);
        work.feedback.entries = vec![crate::track::samples::entry("ann", "Add a test", app.now)];
        let link = work.feedback.entries[0].url.clone();
        app.work = vec![work];
        app.show_work("acme/tool#5");
        press(&mut app, "\n");

        assert_eq!(press(&mut app, "jjo"), [Action::Open(link)], "stays on the last comment");
        assert_eq!(
            press(&mut app, "ko"),
            [Action::Open("https://github.com/acme/tool/pull/9".into())]
        );
        assert_eq!(press(&mut app, "\n"), [Action::HandOff("acme/tool#5".into())]);

        app.work[0].stage = Stage::Merged;
        assert_eq!(press(&mut app, "\nn"), []);
        assert_eq!(press(&mut app, "\ny"), [Action::CleanUp("acme/tool#5".into())]);
    }

    #[test]
    fn the_issue_can_be_opened_even_with_a_pull_request() {
        let mut app = app();
        let mut work = crate::track::samples::work("acme/tool", 5);
        work.pull_request = Some(9);
        app.work = vec![work];
        app.show_work("acme/tool#5");
        let opened = press(&mut app, "oi");
        let link = |path: &str| Action::Open(format!("https://github.com/acme/tool/{path}"));
        assert_eq!(opened, [link("pull/9"), link("issues/5")]);
    }

    #[test]
    fn a_link_can_be_added_from_any_list() {
        let mut app = app();
        assert_eq!(press(&mut app, "n\n"), []);
        assert_eq!(press(&mut app, "nacme/tool#5\n"), [Action::Add("acme/tool#5".into())]);

        let mut saved = crate::track::samples::work("acme/tool", 5);
        saved = Work::saved(saved.candidate, app.now);
        app.work = vec![crate::track::samples::work("acme/tool", 4), saved];
        app.show_work("acme/tool#5");
        assert_eq!(app.cursor, 0, "issues that are not started come first");
        assert_eq!(press(&mut app, "b"), [], "there is no code to read yet");
        assert_eq!(press(&mut app, "\n"), [Action::Inspect("acme/tool#5".into())]);
        assert_eq!(press(&mut app, "\nn"), []);
        assert_eq!(app.mode, Mode::Page("acme/tool#5".into()), "back to the page");
        assert_eq!(press(&mut app, "\ny"), [Action::SetUp("acme/tool#5".into())]);
    }

    #[test]
    fn an_empty_list_ignores_issue_keys() {
        let mut app = App::new(crate::issues::samples::now(), List::default(), vec![]);
        assert_eq!(press(&mut app, "jkespxo\n"), []);
    }
}
