//! Runs the full-screen app: draws, reads keys, and does slow work in the
//! background so the screen never freezes.

mod app;
mod text;
mod ui;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use chrono::Utc;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{EnterAlternateScreen, enable_raw_mode};

use crate::ai::{self, Claude, Review};
use crate::config::Config;
use crate::discover;
use crate::issues::{Issue, parse_link};
use crate::nudge;
use crate::rank::Candidate;
use crate::search::Search;
use crate::store::{FOR_YOU, Feed, Mark, Store};
use crate::track::{Changes, Work};
use crate::workspace;
use app::{Action, App, CHECKING, List, Mode, Progress, Reading};

/// News from background work. `search` is `None` for "For you".
enum Message {
    Progress {
        search: Option<String>,
        progress: Progress,
    },
    Found {
        search: Option<String>,
        result: Result<Feed>,
    },
    /// One batch of reviews.
    Reviewed {
        reviews: Vec<(Issue, Review)>,
        progress: Progress,
    },
    ReviewsDone(Result<()>),
    /// An issue's folder was looked at.
    Inspected {
        key: String,
        result: Result<Changes>,
    },
    /// A pull request was opened, and this is its number.
    Raised {
        key: String,
        result: Result<u32>,
    },
    Pushed {
        key: String,
        result: Result<()>,
    },
    /// The issue behind a link was found.
    Added(Result<Box<Work>>),
    Started(Result<Box<Work>>),
    /// Started issues were checked; anything new is already saved.
    Checked(Result<usize>),
    BriefWritten {
        key: String,
        result: Result<String>,
    },
}

struct Runner {
    app: App,
    store: Store,
    folder: PathBuf,
    config: Config,
    sender: Sender<Message>,
    claude: Claude,
    /// Issues already sent to Claude, so a failed one is not sent again and again.
    sent_for_review: HashSet<String>,
    /// When started issues were last checked. `None` before the first screen is done.
    last_check: Option<Instant>,
}

/// How often started issues are checked while the app is open.
const CHECK_EVERY: Duration = Duration::from_secs(10 * 60);

/// The setting that remembers the last AI choice.
const AI_SETTING: &str = "ai";

/// Opens the app. `ai_choice` skips the question on the first screen.
pub fn run(folder: PathBuf, config: Config, ai_choice: Option<bool>) -> Result<()> {
    let store = Store::open(&folder)?;
    let (sender, messages) = mpsc::channel();
    let mut app = load(&store)?;
    app.workspace = config.workspace.clone();
    app.ai = match ai_choice {
        Some(choice) => choice,
        None => store.setting(AI_SETTING)?.as_deref() == Some("on"),
    };
    let mut runner = Runner {
        app,
        store,
        folder,
        config,
        sender,
        // Off until the choice is made.
        claude: Claude::new(false),
        sent_for_review: HashSet::new(),
        last_check: None,
    };
    match ai_choice {
        Some(_) => runner.begin()?,
        None => runner.app.mode = Mode::Startup,
    }

    let mut terminal = ratatui::try_init().context("could not start the full-screen view")?;
    // Restores the terminal however we leave, including on an error.
    let _guard = TerminalGuard;
    runner.main_loop(&mut terminal, &messages)
}

struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        ratatui::restore();
    }
}

fn load(store: &Store) -> Result<App> {
    let for_you = List::saved(store.feed(FOR_YOU)?);
    let mut searches = Vec::new();
    for name in store.searches()? {
        let list = List::saved(store.feed(&name)?);
        searches.push((name, list));
    }
    let mut app = App::new(Utc::now(), for_you, searches);
    app.pins = store.marked(Mark::Pin)?.into_iter().collect();
    app.work = store.work()?;
    app.news = store.news()?;
    Ok(app)
}

impl Runner {
    fn main_loop(
        &mut self,
        terminal: &mut DefaultTerminal,
        messages: &Receiver<Message>,
    ) -> Result<()> {
        let theme = ui::Theme::detect();
        loop {
            self.app.now = Utc::now();
            self.app.width = terminal.size()?.width;
            terminal.draw(|frame| ui::render(frame, &self.app, &theme))?;

            // Wait briefly for a key, then see if background work has news.
            if event::poll(Duration::from_millis(100))?
                && let Event::Key(key) = event::read()?
                && key.kind != KeyEventKind::Release
                && let Some(action) = self.app.handle_key(key)
            {
                if action == Action::Quit {
                    return Ok(());
                }
                if let Err(error) = self.perform(action, terminal) {
                    self.app.status = Some(format!("{error:#}"));
                }
            }
            while let Ok(message) = messages.try_recv() {
                self.receive(message)?;
            }
            self.review_current_list();
            if self.last_check.is_some_and(|last| last.elapsed() > CHECK_EVERY) {
                self.check_started_issues();
            }
        }
    }

    fn perform(&mut self, action: Action, terminal: &mut DefaultTerminal) -> Result<()> {
        match action {
            Action::Quit => {}
            Action::Begin => self.begin()?,
            Action::SwitchAi(on) => self.switch_ai(on)?,
            Action::Refresh => self.start_refresh()?,
            Action::Find(words) => self.start_search(words)?,
            Action::RemoveSearch(name) => self.store.remove_feed(&name)?,
            Action::Open(url) => open_in_browser(&url)?,
            Action::Skip { repo, number } => self.store.skip(&repo, number)?,
            Action::Pin(repo) => self.store.mark(&repo, Mark::Pin)?,
            Action::Block(repo) => self.store.mark(&repo, Mark::Block)?,
            Action::Add(link) => self.add_issue(&link)?,
            Action::Start(key) => self.start_issue(&key)?,
            Action::SetUp(key) => self.set_up_issue(&key)?,
            Action::WriteBrief(key) => self.write_brief(&key),
            Action::Inspect(key) => {
                self.store.mark_seen(&key)?;
                self.app.news = self.store.news()?;
                self.inspect(&key);
            }
            Action::HandOff(key) => {
                let (_, text) = workspace::write_handoff(&self.find_work(&key)?, &self.folder)?;
                self.app.read(key, Reading::Handoff, &text);
            }
            Action::OpenClaude(key) => {
                let work = self.find_work(&key)?;
                workspace::enter(&work)?;
                let (file, _) = workspace::write_handoff(&work, &self.folder)?;
                self.leave_for(ai::open(&work.folder, &file), terminal)?;
                self.inspect(&key);
            }
            Action::OpenShell(key) => {
                let work = self.find_work(&key)?;
                workspace::enter(&work)?;
                let shell = std::env::var_os("SHELL").unwrap_or_else(|| "sh".into());
                let mut command = Command::new(shell);
                command.current_dir(&work.folder);
                self.leave_for(command, terminal)?;
                self.inspect(&key);
            }
            Action::Draft(key) => self.show_draft(key)?,
            Action::EditDraft(key) => {
                let file = workspace::save_draft(&self.find_work(&key)?, &self.folder)?;
                self.leave_for(editor(&file), terminal)?;
                self.show_draft(key)?;
            }
            Action::Raise(key) => {
                let work = self.find_work(&key)?;
                let draft = workspace::draft(&work, &self.folder)?;
                self.app.busy = Some(String::from("opening the pull request"));
                self.in_background(move || Message::Raised {
                    key,
                    result: workspace::raise(&work, &draft),
                });
            }
            Action::Push(key) => {
                let work = self.find_work(&key)?;
                self.app.busy = Some(String::from("pushing"));
                self.in_background(move || Message::Pushed { key, result: workspace::push(&work) });
            }
            Action::CleanUp(key) => {
                workspace::clean_up(
                    &self.find_work(&key)?,
                    &self.app.work,
                    &self.config.workspace()?,
                )?;
                self.store.update_work(&key, |work| {
                    work.folder = PathBuf::new();
                    work.branch.clear();
                })?;
                self.app.changes.remove(&key);
                self.app.work = self.store.work()?;
                self.app.status = Some(String::from("Cleaned up"));
            }
            Action::Check => self.check_started_issues(),
            Action::Seen(key) => {
                self.store.mark_seen(&key)?;
                self.app.news = self.store.news()?;
            }
            Action::Drop(key) => {
                self.store.remove_work(&key)?;
                self.app.work = self.store.work()?;
                self.app.news = self.store.news()?;
                self.app.status = Some(format!("Removed {key}"));
                self.reload_lists()?;
            }
            Action::Unpin(repo) => self.store.unmark(&repo, Mark::Pin)?,
        }
        Ok(())
    }

    fn begin(&mut self) -> Result<()> {
        self.switch_ai(self.app.ai)?;
        self.check_started_issues();
        self.refresh_if_old()
    }

    fn switch_ai(&mut self, on: bool) -> Result<()> {
        self.claude.switch(on);
        if on {
            // Try again what was left when it was switched off, or failed.
            self.sent_for_review.clear();
        }
        self.store.set_setting(AI_SETTING, if on { "on" } else { "off" })
    }

    /// Sends the current list's unreviewed issues to Claude, if AI is on.
    fn review_current_list(&mut self) {
        let list = self.app.list(&self.app.current());
        if !self.claude.is_on() || self.app.reviewing.is_some() || list.loading.is_some() {
            return;
        }
        let candidates: Vec<Candidate> = list
            .feed
            .iter()
            .flat_map(|feed| &feed.candidates)
            .filter(|c| c.review.is_none() && !self.sent_for_review.contains(&c.issue.key()))
            .cloned()
            .collect();
        if candidates.is_empty() {
            return;
        }
        self.sent_for_review.extend(candidates.iter().map(|c| c.issue.key()));
        self.app.reviewing = Some(Progress { done: 0, total: candidates.len() });

        let (claude, sender) = (self.claude.clone(), self.sender.clone());
        let (folder, model) = (self.folder.clone(), self.config.review_model.clone());
        thread::spawn(move || {
            let result = review_all(&claude, &model, &folder, &candidates, &sender);
            let _ = sender.send(Message::ReviewsDone(result));
        });
    }

    fn check_started_issues(&mut self) {
        self.last_check = Some(Instant::now());
        let (folder, sender) = (self.folder.clone(), self.sender.clone());
        thread::spawn(move || {
            let result = Store::open(&folder).and_then(|store| nudge::check(&store));
            let _ = sender.send(Message::Checked(result.map(|news| news.len())));
        });
    }

    fn start_issue(&mut self, key: &str) -> Result<()> {
        let candidate = self
            .app
            .selected()
            .filter(|candidate| candidate.issue.key() == key)
            .cloned()
            .with_context(|| format!("{key} is no longer listed"))?;
        let folder = self.config.workspace()?;
        self.app.busy = Some(format!("setting up {key}"));
        self.in_background(move || {
            Message::Started(workspace::start(&candidate, &folder).map(Box::new))
        });
        Ok(())
    }

    fn set_up_issue(&mut self, key: &str) -> Result<()> {
        let work = self.find_work(key)?;
        let folder = self.config.workspace()?;
        self.app.busy = Some(format!("setting up {key}"));
        self.in_background(move || {
            Message::Started(workspace::set_up(work, &folder).map(Box::new))
        });
        Ok(())
    }

    fn add_issue(&mut self, link: &str) -> Result<()> {
        let (repo, number) = parse_link(link)?;
        self.app.busy = Some(format!("looking up {repo}#{number}"));
        self.in_background(move || Message::Added(workspace::find(&repo, number).map(Box::new)));
        Ok(())
    }

    fn show_draft(&mut self, key: String) -> Result<()> {
        let work = self.find_work(&key)?;
        let draft = workspace::draft(&work, &self.folder)?;
        self.app.read(key, Reading::PullRequest, &draft.text());
        if !draft.mentions(work.candidate.issue.number) {
            self.app.status = Some(format!("It does not mention #{}", work.candidate.issue.number));
        }
        Ok(())
    }

    /// Looks at an issue's folder. Large projects take a moment.
    fn inspect(&self, key: &str) {
        if let Some(work) = self.app.find_work(key).filter(|work| work.is_set_up()).cloned() {
            self.in_background(move || Message::Inspected {
                key: work.key(),
                result: workspace::changes(&work),
            });
        }
    }

    /// Gives the terminal to another program until it is closed.
    fn leave_for(&mut self, mut command: Command, terminal: &mut DefaultTerminal) -> Result<()> {
        let name = command.get_program().to_string_lossy().into_owned();
        ratatui::restore();
        println!("Opening {name}. Close it to come back to quarry.");
        let result = command.status();
        enable_raw_mode()?;
        execute!(std::io::stdout(), EnterAlternateScreen)?;
        terminal.clear()?;
        result.with_context(|| format!("could not run {name}; is it installed?"))?;
        Ok(())
    }

    fn find_work(&self, key: &str) -> Result<Work> {
        self.app.find_work(key).cloned().with_context(|| format!("{key} is no longer in My work"))
    }

    /// Does slow work without freezing the screen.
    fn in_background(&self, work: impl FnOnce() -> Message + Send + 'static) {
        let sender = self.sender.clone();
        thread::spawn(move || {
            // Sending fails only when the app has already closed.
            let _ = sender.send(work());
        });
    }

    fn write_brief(&mut self, key: &str) {
        let Some(work) = self.app.find_work(key).cloned() else {
            return;
        };
        if self.app.busy.is_some() {
            self.app.status = Some(String::from("Still busy with the last one"));
            return;
        }
        self.app.busy = Some(format!("Claude is reading {}", work.candidate.issue.repo));
        let (claude, sender) = (self.claude.clone(), self.sender.clone());
        let model = self.config.brief_model.clone();
        thread::spawn(move || {
            let result = ai::brief(&claude, &model, &work.folder, &work.candidate);
            let _ = sender.send(Message::BriefWritten { key: work.key(), result });
        });
    }

    fn refresh_if_old(&mut self) -> Result<()> {
        let is_fresh = self
            .app
            .for_you
            .feed
            .as_ref()
            .is_some_and(|feed| Utc::now() - feed.fetched_at < chrono::Duration::days(1));
        if is_fresh { Ok(()) } else { self.start_refresh() }
    }

    fn start_refresh(&mut self) -> Result<()> {
        let folder = self.folder.clone();
        let config = self.store.with_marks(&self.config)?;
        self.look_for_issues(None, move |progress| {
            let store = Store::open(&folder)?;
            Ok(discover::refresh(&store, &config, progress)?.feed)
        });
        Ok(())
    }

    fn start_search(&mut self, words: String) -> Result<()> {
        // Check the words first, so a typo does not leave an empty search.
        let search = Search::parse(&words)?;
        let is_new = self.app.show_search(&words);
        let list = self.app.list_mut(Some(&words));
        let is_recent = list.as_ref().is_some_and(|list| {
            list.loading.is_some()
                || list
                    .feed
                    .as_ref()
                    .is_some_and(|feed| Utc::now() - feed.fetched_at < chrono::Duration::minutes(5))
        });
        if !is_new && is_recent {
            return Ok(());
        }
        let config = self.store.with_marks(&self.config)?;
        self.look_for_issues(Some(words), move |progress| {
            let found = discover::find(&search, &config, progress)?;
            Ok(Feed { fetched_at: Utc::now(), candidates: found.candidates })
        });
        Ok(())
    }

    /// Runs `work` in the background and reports back through messages.
    fn look_for_issues(
        &mut self,
        search: Option<String>,
        work: impl FnOnce(&(dyn Fn(usize, usize) + Sync)) -> Result<Feed> + Send + 'static,
    ) {
        if let Some(list) = self.app.list_mut(search.as_deref()) {
            list.loading = Some(Progress::default());
            list.error = None;
        }
        let sender = self.sender.clone();
        thread::spawn(move || {
            // Sending fails only when the app has already closed.
            let report = |done, total| {
                let progress = Progress { done, total };
                let _ = sender.send(Message::Progress { search: search.clone(), progress });
            };
            let result = work(&report);
            let _ = sender.send(Message::Found { search: search.clone(), result });
        });
    }

    /// Reads all lists again, keeping the cursor on the same issue even if
    /// a review moved it to another lane.
    fn reload_lists(&mut self) -> Result<()> {
        let selected = self.app.selected().map(|candidate| candidate.issue.key());
        self.app.for_you.feed = self.store.feed(FOR_YOU)?;
        for (name, list) in &mut self.app.searches {
            list.feed = self.store.feed(name)?;
        }
        let position = self.app.visible().iter().position(|c| Some(c.issue.key()) == selected);
        if let Some(position) = position {
            self.app.cursor = position;
        }
        self.app.clamp_cursor();
        Ok(())
    }

    fn receive(&mut self, message: Message) -> Result<()> {
        match message {
            Message::Reviewed { reviews, progress } => {
                for (issue, review) in &reviews {
                    self.store.save_review(issue, review)?;
                }
                self.app.reviewing = Some(progress);
                self.reload_lists()?;
            }
            Message::ReviewsDone(result) => {
                self.app.reviewing = None;
                // Being switched off halfway is not a problem to report.
                if let Err(error) = result
                    && self.claude.is_on()
                {
                    self.app.status = Some(format!("{error:#}"));
                }
            }
            Message::Checked(result) => {
                self.app.work = self.store.work()?;
                self.app.news = self.store.news()?;
                self.app.clamp_cursor();
                match result {
                    Err(error) => {
                        self.app.status = Some(format!("could not check your issues: {error:#}"));
                    }
                    // Only worth saying to someone who asked.
                    Ok(count) if self.app.status.as_deref() == Some(CHECKING) => {
                        let found = if count == 0 { "Nothing new" } else { "There is news" };
                        self.app.status = Some(String::from(found));
                    }
                    Ok(_) => {}
                }
            }
            Message::Inspected { key, result } => match result {
                Ok(changes) => {
                    self.app.changes.insert(key, changes);
                }
                Err(error) => self.app.status = Some(format!("{error:#}")),
            },
            Message::Raised { key, result } => {
                self.app.busy = None;
                match result {
                    Ok(number) => {
                        self.store.update_work(&key, |work| work.raised(number))?;
                        self.app.work = self.store.work()?;
                        self.app.status = Some(format!("Opened #{number}; press o to see it"));
                    }
                    Err(error) => self.app.status = Some(format!("{error:#}")),
                }
                // Even after an error the branch may have been pushed.
                self.inspect(&key);
            }
            Message::Pushed { key, result } => {
                self.app.busy = None;
                self.app.status = Some(match result {
                    Ok(()) => String::from("Pushed"),
                    Err(error) => format!("{error:#}"),
                });
                self.inspect(&key);
            }
            Message::Added(result) => {
                self.app.busy = None;
                match result {
                    Ok(work) => {
                        let is_new = self.store.add_work(&work)?;
                        self.app.work = self.store.work()?;
                        self.reload_lists()?;
                        let key = work.key();
                        self.app.show_work(&key);
                        let what = if is_new { "Added" } else { "Already in My work:" };
                        self.app.status = Some(format!("{what} {key}"));
                    }
                    Err(error) => self.app.status = Some(format!("{error:#}")),
                }
            }
            Message::Started(result) => {
                self.app.busy = None;
                let work = match result {
                    Ok(work) => work,
                    Err(error) => {
                        self.app.status = Some(format!("{error:#}"));
                        return Ok(());
                    }
                };
                self.store.save_work(&work)?;
                self.app.work = self.store.work()?;
                self.reload_lists()?;
                self.app.status = Some(format!("{} is ready in My work", work.key()));
                self.inspect(&work.key());
                if self.claude.is_on() {
                    self.write_brief(&work.key());
                }
            }
            Message::BriefWritten { key, result } => {
                self.app.busy = None;
                match result {
                    Ok(brief) => {
                        // Does nothing if it was dropped while Claude was reading.
                        self.store.update_work(&key, |work| {
                            let basics = workspace::basic_brief(work);
                            work.brief = format!("{brief}\n\n---\n\n{basics}");
                        })?;
                        self.app.work = self.store.work()?;
                        self.app.status = Some(format!("The brief for {key} is ready"));
                    }
                    Err(error) => self.app.status = Some(format!("{error:#}")),
                }
            }
            Message::Progress { search, progress } => {
                if let Some(list) = self.app.list_mut(search.as_deref()) {
                    list.loading = Some(progress);
                }
            }
            Message::Found { search, result } => {
                // The search may have been removed while it was running.
                let Some(list) = self.app.list_mut(search.as_deref()) else {
                    return Ok(());
                };
                list.loading = None;
                match result {
                    Ok(feed) => {
                        // Saved first, then read back without skipped issues.
                        let name = search.as_deref().unwrap_or(FOR_YOU);
                        self.store.save_feed(name, &feed)?;
                        list.feed = self.store.feed(name)?;
                        self.app.clamp_cursor();
                    }
                    Err(error) => {
                        list.error = Some(format!("{error:#}"));
                        self.app.status = Some(format!("{error:#}"));
                    }
                }
            }
        }
        Ok(())
    }
}

/// Reviews issues a few batches at a time, sending each batch as soon as it
/// is ready. After a failure no new batch is started.
fn review_all(
    claude: &Claude,
    model: &str,
    folder: &Path,
    candidates: &[Candidate],
    sender: &Sender<Message>,
) -> Result<()> {
    const AT_ONCE: usize = 3;
    let batches = Mutex::new(candidates.chunks(ai::BATCH));
    let next_batch = || batches.lock().ok().and_then(|mut batches| batches.next());
    let done = AtomicUsize::new(0);

    let work = || -> Result<()> {
        while let Some(batch) = next_batch() {
            let result = ai::review(claude, model, folder, batch);
            if result.is_err() {
                while next_batch().is_some() {}
            }
            let reviews = result?
                .into_iter()
                .filter_map(|(key, review)| {
                    let candidate = batch.iter().find(|c| c.issue.key() == key)?;
                    Some((candidate.issue.clone(), review))
                })
                .collect();
            let done = done.fetch_add(batch.len(), Ordering::SeqCst) + batch.len();
            let progress = Progress { done, total: candidates.len() };
            let _ = sender.send(Message::Reviewed { reviews, progress });
        }
        Ok(())
    };
    thread::scope(|scope| {
        let workers: Vec<_> = (0..AT_ONCE).map(|_| scope.spawn(work)).collect();
        workers.into_iter().try_for_each(|worker| {
            worker.join().unwrap_or_else(|_| Err(anyhow!("a review stopped unexpectedly")))
        })
    })
}

/// Your editor, which may be set with options, such as `code --wait`.
fn editor(file: &Path) -> Command {
    let setting = ["VISUAL", "EDITOR"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.trim().is_empty())
        .unwrap_or_else(|| String::from("vi"));
    let mut words = setting.split_whitespace();
    let mut command = Command::new(words.next().unwrap_or("vi"));
    command.args(words).arg(file);
    command
}

/// Links of checks are chosen by whoever set them up, so only web pages open.
fn open_in_browser(url: &str) -> Result<()> {
    if !url.starts_with("https://") {
        bail!("not a web page: {url}");
    }
    let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    Command::new(program)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("could not run {program}"))?;
    Ok(())
}
