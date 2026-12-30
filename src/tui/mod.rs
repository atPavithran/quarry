//! Runs the full-screen app: draws, reads keys, and does slow work in the
//! background so the screen never freezes.

mod app;
mod ui;

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::Utc;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEventKind};

use crate::config::Config;
use crate::discover;
use crate::search::Search;
use crate::store::{FOR_YOU, Feed, Mark, Store};
use app::{Action, App, List, Progress};

/// News from background work. `search` is `None` for "For you".
enum Message {
    Progress { search: Option<String>, progress: Progress },
    Found { search: Option<String>, result: Result<Feed> },
}

struct Runner {
    app: App,
    store: Store,
    folder: PathBuf,
    config: Config,
    sender: Sender<Message>,
}

pub fn run(folder: PathBuf, config: Config) -> Result<()> {
    let store = Store::open(&folder)?;
    let (sender, messages) = mpsc::channel();
    let mut runner = Runner { app: load(&store)?, store, folder, config, sender };
    runner.refresh_if_old()?;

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
                if let Err(error) = self.perform(action) {
                    self.app.status = Some(error.to_string());
                }
            }
            while let Ok(message) = messages.try_recv() {
                self.receive(message)?;
            }
        }
    }

    fn perform(&mut self, action: Action) -> Result<()> {
        match action {
            Action::Quit => {}
            Action::Refresh => self.start_refresh()?,
            Action::Find(words) => self.start_search(words)?,
            Action::RemoveSearch(name) => self.store.remove_feed(&name)?,
            Action::Open(url) => open_in_browser(&url)?,
            Action::Skip { repo, number } => self.store.skip(&repo, number)?,
            Action::Pin(repo) => self.store.mark(&repo, Mark::Pin)?,
            Action::Block(repo) => self.store.mark(&repo, Mark::Block)?,
            Action::Unpin(repo) => self.store.unmark(&repo, Mark::Pin)?,
        }
        Ok(())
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

    fn receive(&mut self, message: Message) -> Result<()> {
        match message {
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

fn open_in_browser(url: &str) -> Result<()> {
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
