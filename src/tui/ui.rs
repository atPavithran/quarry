//! Draws the app. Drawing only reads the state, never changes it.
//!
//! The look follows loom (https://github.com/wreckage0907/loom): a near-black
//! ground, one light ink, greys for everything secondary, and one box.
//! `NO_COLOR` turns the colours off.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use unicode_width::UnicodeWidthStr;

use super::app::{App, List, Mode, Pane, Reading, Section};
use super::text::{fit, wrap};
use crate::rank::{Candidate, Lane};
use crate::track::{Changes, Entry, Stage, Step, Work};

const LEFT_WIDTH: u16 = 26;

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    ground: Style,
    ink: Style,
    dim: Style,
    faint: Style,
    selected: Style,
    /// The current list, while the other pane has the keyboard.
    resting: Style,
    caret: Style,
}

impl Theme {
    pub fn detect() -> Self {
        match std::env::var_os("NO_COLOR") {
            Some(value) if !value.is_empty() => Self::plain(),
            _ => Self::dark(),
        }
    }

    fn dark() -> Self {
        let grey = |value| Color::Rgb(value, value, value);
        Self {
            ground: Style::new().bg(grey(20)).fg(grey(225)),
            ink: Style::new().fg(grey(225)),
            dim: Style::new().fg(grey(140)),
            faint: Style::new().fg(grey(88)),
            selected: Style::new().bg(grey(54)),
            resting: Style::new().bg(grey(36)),
            caret: Style::new().bg(grey(225)).fg(grey(20)),
        }
    }

    pub fn plain() -> Self {
        let none = Style::new();
        Self {
            ground: none,
            ink: none,
            dim: none,
            faint: none,
            selected: none.add_modifier(Modifier::REVERSED),
            resting: none.add_modifier(Modifier::UNDERLINED),
            caret: none.add_modifier(Modifier::REVERSED),
        }
    }
}

pub fn render(frame: &mut Frame, app: &App, theme: &Theme) {
    let area = frame.area();
    frame.render_widget(Block::new().style(theme.ground), area);
    if area.width < 60 || area.height < 12 {
        frame.render_widget(Paragraph::new(" quarry: make the terminal bigger"), area);
        return;
    }

    let [header, _, middle, _] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(8),
        Constraint::Length(1),
    ])
    .areas(area);
    frame.render_widget(header_line(app, theme, header.width), header);

    let outer = Rect { x: middle.x + 2, width: middle.width - 4, ..middle };
    let block = boxed("quarry", theme);
    let inner = block.inner(outer);
    frame.render_widget(block, outer);

    let [_, prompt, rule, body, _, hints] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(inner);
    frame.render_widget(prompt_line(app, theme, prompt.width), prompt);
    frame.render_widget(Line::styled("─".repeat(rule.width.into()), theme.faint), rule);

    let [left, divider, right] = Layout::horizontal([
        Constraint::Length(LEFT_WIDTH),
        Constraint::Length(1),
        Constraint::Min(10),
    ])
    .areas(body);
    frame.render_widget(Paragraph::new(section_lines(app, theme, left)), left);
    let bar: Vec<Line> = (0..divider.height).map(|_| Line::styled("│", theme.faint)).collect();
    frame.render_widget(Paragraph::new(bar), divider);
    frame.render_widget(Paragraph::new(issue_lines(app, theme, right)), right);
    frame.render_widget(hint_line(app, theme).centered(), hints);

    match &app.mode {
        Mode::Confirm { question, back, .. } => {
            if let Mode::Page(key) = back.as_ref() {
                render_page(frame, app, key, theme);
            }
            render_confirm(frame, question, theme);
        }
        Mode::Page(key) => render_page(frame, app, key, theme),
        Mode::Read { key, what, lines, scroll } => {
            render_reader(frame, app, key, *what, lines, *scroll, theme);
        }
        Mode::Help => render_help(frame, theme),
        Mode::Startup => render_startup(frame, app, theme),
        _ => {}
    }
}

fn boxed(title: &'static str, theme: &Theme) -> Block<'static> {
    Block::new().borders(Borders::ALL).border_style(theme.faint).title(Line::from(vec![
        Span::styled("─ ", theme.faint),
        Span::styled(title, theme.ink.add_modifier(Modifier::BOLD)),
        Span::raw(" "),
    ]))
}

fn header_line(app: &App, theme: &Theme, width: u16) -> Line<'static> {
    let left = match &app.for_you.feed {
        Some(feed) => format!("updated {}", age(app.now - feed.fetched_at)),
        None => String::from("nothing saved yet"),
    };
    let ai = match (app.ai, app.reviewing) {
        (_, Some(progress)) => format!("AI reviewing {}/{}", progress.done, progress.total),
        (true, None) => String::from("AI on"),
        (false, None) => String::from("AI off"),
    };
    let count = plural(app.count(&Section::ForYou), "issue");
    let news = match app.unseen() {
        0 => String::new(),
        unseen => format!(" │ {unseen} new in My work"),
    };
    spread(
        vec![Span::raw("  "), Span::styled(left, theme.dim)],
        vec![
            Span::styled(ai, theme.dim),
            Span::styled(" │ ", theme.faint),
            Span::styled(format!("{count} for you{news}"), theme.ink),
            Span::raw("  "),
        ],
        width,
    )
}

/// The line under the title: what is being typed, or what just happened.
fn prompt_line(app: &App, theme: &Theme, width: u16) -> Line<'static> {
    let bold = theme.ink.add_modifier(Modifier::BOLD);
    let mut left = vec![Span::raw("  ")];
    match &app.mode {
        Mode::Find(text) => {
            left.push(Span::styled("find on GitHub: ", bold));
            left.push(Span::styled(text.clone(), theme.ink));
            left.push(Span::styled(" ", theme.caret));
            if text.is_empty() {
                left.push(Span::styled(" rust llm size:small", theme.faint));
            }
        }
        Mode::Add(text) => {
            left.push(Span::styled("issue link: ", bold));
            // The end of a long link matters more than its start.
            let room = usize::from(width).saturating_sub(30);
            let hidden = text.chars().count().saturating_sub(room);
            left.push(Span::styled(text.chars().skip(hidden).collect::<String>(), theme.ink));
            left.push(Span::styled(" ", theme.caret));
            if text.is_empty() {
                left.push(Span::styled(" https://github.com/owner/name/issues/42", theme.faint));
            }
        }
        Mode::Filter => {
            left.push(Span::styled("filter: ", bold));
            left.push(Span::styled(app.filter.clone(), theme.ink));
            left.push(Span::styled(" ", theme.caret));
        }
        _ if !app.filter.is_empty() => {
            left.push(Span::styled("filter: ", bold));
            left.push(Span::styled(app.filter.clone(), theme.ink));
        }
        _ => left.push(Span::styled("/ to filter   f to find on GitHub", theme.faint)),
    }

    let used: usize = left.iter().map(|span| span.content.width()).sum();
    let room = usize::from(width).saturating_sub(used + 4);
    let right = match (&app.status, app.list(&app.current()).loading) {
        (None, _) if app.busy.is_some() => {
            Span::styled(fit(app.busy.as_deref().unwrap_or_default(), room), theme.ink)
        }
        (Some(status), _) => Span::styled(fit(status, room), theme.ink),
        (None, Some(progress)) if progress.total > 0 => Span::styled(
            fit(&format!("reading projects {}/{}", progress.done, progress.total), room),
            theme.dim,
        ),
        (None, Some(_)) => Span::styled(fit("searching GitHub", room), theme.dim),
        (None, None) => Span::styled(fit(&plural(app.row_count(), "issue"), room), theme.faint),
    };
    spread(left, vec![right, Span::raw("  ")], width)
}

fn section_lines(app: &App, theme: &Theme, area: Rect) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mut selected_line = 0;
    for (position, section) in app.sections().iter().enumerate() {
        let is_first_search = matches!(section, Section::Search(_))
            && Some(position)
                == app.sections().iter().position(|s| matches!(s, Section::Search(_)));
        if is_first_search {
            lines.push(Line::default());
            lines.push(Line::styled("    Your searches", theme.faint));
        }

        let name = match section {
            Section::ForYou => "For you",
            Section::Lane(lane) => lane.name(),
            Section::Work => "My work",
            Section::Search(name) => name,
        };
        let is_loading = matches!(section, Section::ForYou | Section::Search(_))
            && app.list(section).loading.is_some();
        let count = if is_loading { String::from("…") } else { app.count(section).to_string() };

        let is_selected = position == app.section;
        let has_keyboard = is_selected && app.focus == Pane::Sections;
        if is_selected {
            selected_line = lines.len();
        }
        let room = usize::from(area.width).saturating_sub(6 + count.len());
        let line = spread(
            vec![
                Span::raw(if has_keyboard { "  ❯ " } else { "    " }),
                Span::styled(fit(name, room), theme.ink),
            ],
            vec![Span::styled(count, theme.faint), Span::raw(" ")],
            area.width,
        );
        lines.push(line.style(match (is_selected, has_keyboard) {
            (true, true) => theme.selected,
            (true, false) => theme.resting,
            _ => Style::new(),
        }));
    }
    scroll(lines, selected_line, selected_line, area.height)
}

fn issue_lines(app: &App, theme: &Theme, area: Rect) -> Vec<Line<'static>> {
    if app.current() == Section::Work {
        return work_lines(app, theme, area);
    }
    let visible = app.visible();
    if visible.is_empty() {
        return empty_message(app, theme, area.width);
    }
    let mut lines = Vec::new();
    let mut lane: Option<Lane> = None;
    let mut selected = (0, 0);
    for (row, candidate) in visible.iter().enumerate() {
        if lane != Some(candidate.lane) {
            if lane.is_some() {
                lines.push(Line::default());
            }
            lines.push(group_line(candidate.lane.name(), theme, area.width));
            lane = Some(candidate.lane);
        }
        let is_selected = row == app.cursor;
        let is_expanded = app.expanded.as_ref() == Some(&candidate.issue.key());
        let first = lines.len();
        let pin = if app.pins.contains(&candidate.issue.repo) { "* " } else { "" };
        let language = candidate.project.language_name();
        let line = Row {
            title: &candidate.issue.title,
            about: format!("{pin}{language} · {}", candidate.issue.repo),
            when: app.now - candidate.issue.updated_at,
            is_selected,
            is_expanded,
        };
        lines.push(line.draw(app, theme, area.width));
        if is_expanded {
            lines.extend(details(app, candidate, theme, area.width));
        }
        if is_selected {
            selected = (first, lines.len() - 1);
        }
    }
    scroll(lines, selected.0, selected.1, area.height)
}

fn work_lines(app: &App, theme: &Theme, area: Rect) -> Vec<Line<'static>> {
    let visible = app.visible_work();
    if visible.is_empty() {
        return message(
            "Nothing here yet.",
            "Press enter on an issue in another list, or n to add one by its link.",
            theme,
            area.width,
        );
    }
    let mut lines = Vec::new();
    let mut selected = (0, 0);
    let mut stage = None;
    for (row, work) in visible.iter().enumerate() {
        if stage != Some(work.stage) {
            if stage.is_some() {
                lines.push(Line::default());
            }
            lines.push(group_line(work.stage.name(), theme, area.width));
            stage = Some(work.stage);
        }
        let is_expanded = app.expanded.as_ref() == Some(&work.key());
        let first = lines.len();
        let has_news = app.news.iter().any(|news| !news.seen && news.issue == work.key());
        let mark = if has_news { "new · " } else { "" };
        let language = work.candidate.project.language_name();
        let line = Row {
            title: &work.candidate.issue.title,
            about: format!("{mark}{language} · {}", work.key()),
            when: app.now - work.started_at,
            is_selected: row == app.cursor,
            is_expanded,
        };
        lines.push(line.draw(app, theme, area.width));
        if is_expanded {
            let room = usize::from(area.width).saturating_sub(DETAIL_INDENT + 2);
            let rows = vec![
                ("News", news_lines(app, &work.key(), room)),
                ("Folder", wrap(&work.folder.display().to_string(), room)),
                ("Branch", wrap(&work.branch, room)),
                ("Link", vec![fit(&work.url(), room)]),
            ];
            lines.extend(detail_lines(rows, theme));
        }
        if row == app.cursor {
            selected = (first, lines.len() - 1);
        }
    }
    scroll(lines, selected.0, selected.1, area.height)
}

/// Explains an empty list instead of leaving it blank.
fn empty_message(app: &App, theme: &Theme, width: u16) -> Vec<Line<'static>> {
    let list: &List = app.list(&app.current());
    let (title, advice) = if !app.filter.is_empty() {
        ("Nothing matches the filter.", String::from("Press esc to clear it."))
    } else if let Some(error) = &list.error {
        ("Something went wrong.", error.clone())
    } else if list.loading.is_some() {
        ("Looking for issues.", String::from("The first time can take a minute or two."))
    } else {
        ("No unclaimed issues here.", String::from("Press r to look again, or f to search."))
    };
    message(title, &advice, theme, width)
}

fn message(title: &'static str, advice: &str, theme: &Theme, width: u16) -> Vec<Line<'static>> {
    let room = usize::from(width).saturating_sub(6);
    let mut lines =
        vec![Line::default(), Line::from(vec![Span::raw("   "), Span::styled(title, theme.ink)])];
    lines.extend(
        wrap(advice, room)
            .into_iter()
            .map(|text| Line::from(vec![Span::raw("   "), Span::styled(text, theme.dim)])),
    );
    lines
}

fn group_line(name: &str, theme: &Theme, width: u16) -> Line<'static> {
    let rule = usize::from(width).saturating_sub(name.width() + 5);
    Line::from(vec![
        Span::styled(format!("   {name} "), theme.dim.add_modifier(Modifier::BOLD)),
        Span::styled("─".repeat(rule), theme.faint),
    ])
}

/// One line of the right pane.
struct Row<'a> {
    title: &'a str,
    about: String,
    when: chrono::Duration,
    is_selected: bool,
    is_expanded: bool,
}

impl Row<'_> {
    fn draw(&self, app: &App, theme: &Theme, width: u16) -> Line<'static> {
        let has_keyboard = self.is_selected && app.focus == Pane::Issues;
        let when = format!("{:>5}", short_age(self.when));

        // The title matters most, so the rest gives way first.
        let room = usize::from(width).saturating_sub(5 + when.width() + 2);
        let about = fit(&self.about, if room < 60 { room / 3 } else { room / 2 });
        let title = fit(self.title, room.saturating_sub(about.width() + 2));

        let title_style =
            if self.is_selected { theme.ink.add_modifier(Modifier::BOLD) } else { theme.ink };
        let line = spread(
            vec![
                Span::styled(if self.is_expanded { "   ⌄ " } else { "   › " }, theme.faint),
                Span::styled(title, title_style),
            ],
            vec![Span::styled(about, theme.dim), Span::styled(when, theme.dim), Span::raw("  ")],
            width,
        );
        if has_keyboard { line.style(theme.selected) } else { line }
    }
}

const DETAIL_LABEL: usize = 10;
const DETAIL_INDENT: usize = 7 + DETAIL_LABEL;

/// Labels on the left, text on the right.
fn detail_lines(rows: Vec<(&'static str, Vec<String>)>, theme: &Theme) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for (label, texts) in rows {
        for (index, text) in texts.into_iter().enumerate() {
            let label = if index == 0 { label } else { "" };
            lines.push(Line::from(vec![
                Span::styled(format!("       {label:<DETAIL_LABEL$}"), theme.faint),
                Span::styled(text, theme.dim),
            ]));
        }
    }
    lines
}

fn details(app: &App, candidate: &Candidate, theme: &Theme, width: u16) -> Vec<Line<'static>> {
    const BODY_LINES: usize = 8;
    let issue = &candidate.issue;
    let room = usize::from(width).saturating_sub(DETAIL_INDENT + 2);

    let mut rows = vec![
        ("Issue", wrap(&format!("{}  {}", issue.key(), issue.title), room)),
        ("Status", vec![status_summary(candidate)]),
        ("Project", wrap(&project_summary(candidate), room)),
    ];
    if let Some(review) = &candidate.review {
        rows.push(("Asks", wrap(&review.asks, room)));
        rows.push(("Learn", wrap(&review.learn, room)));
        rows.push(("Risks", wrap(&review.risks, room)));
        if review.ask_first {
            rows.push(("First", vec![String::from("agree on the approach with a maintainer")]));
        }
    }
    if !issue.labels.is_empty() {
        rows.push(("Labels", wrap(&issue.labels.join(", "), room)));
    }
    rows.push((
        "Opened",
        vec![format!(
            "{} · {}",
            age(app.now - issue.created_at),
            plural(issue.comment_count as usize, "comment")
        )],
    ));
    let mut says: Vec<String> = issue
        .body
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("<!--"))
        .flat_map(|line| wrap(line, room))
        .take(BODY_LINES + 1)
        .collect();
    if says.len() > BODY_LINES {
        says[BODY_LINES] = String::from("…  press o to read the rest");
    }
    if !says.is_empty() {
        rows.push(("Says", says));
    }

    detail_lines(rows, theme)
}

fn status_summary(candidate: &Candidate) -> String {
    let review = match &candidate.review {
        Some(review) => format!("clarity {}/5", review.clarity),
        None => String::from("not AI-reviewed"),
    };
    format!("{} · {} · {review}", candidate.size.name(), candidate.claim.name())
}

fn project_summary(candidate: &Candidate) -> String {
    let project = &candidate.project;
    let mut summary = format!("{} stars · {}", thousands(project.stars), project.merge_summary());
    if let Some(hours) = project.median_merge_hours {
        summary.push_str(&match hours {
            0..48 => format!(", usually in {}", plural(hours.max(1) as usize, "hour")),
            _ => format!(", usually in {} days", hours / 24),
        });
    }
    summary
}

fn hint_line(app: &App, theme: &Theme) -> Line<'static> {
    let hints = match (&app.mode, app.focus) {
        (Mode::Find(_), _) => "enter search  |  esc cancel",
        (Mode::Add(_), _) => "enter add  |  esc cancel",
        (Mode::Filter, _) => "↑/↓ nav  |  enter keep  |  esc clear",
        (_, Pane::Sections) => "↑/↓ nav | → issues | f find | d remove search | ? help",
        _ if app.current() == Section::Work => {
            "enter open | n add link | o browser | c Claude Code | d remove | ? help"
        }
        _ => "↑/↓ nav | ← lists | enter start | e expand | s skip | ? help",
    };
    Line::styled(hints, theme.dim)
}

const HELP: [(&str, &str); 19] = [
    ("↑ ↓ ← →", "move around (or h j k l)"),
    ("e, space", "show or hide details"),
    ("enter", "start: fork, clone and make a branch"),
    ("", "  in My work: open the issue's page"),
    ("/", "filter the listed issues"),
    ("f", "find issues on GitHub: rust llm"),
    ("", "  size:small  stars:5000  label:bug"),
    ("n", "add an issue to My work by its link"),
    ("o", "open in the browser"),
    ("s", "skip this issue for good"),
    ("p", "pin the project: always check it"),
    ("x", "block the project: never show it"),
    ("r", "look for new issues"),
    ("a", "turn AI review on or off"),
    ("c, t", "in My work: Claude Code, or a terminal"),
    ("v, b", "in My work: brief, or a new one by Claude"),
    ("d", "remove a search, or an issue in My work"),
    ("q", "quit"),
    ("", ""),
];

fn render_startup(frame: &mut Frame, app: &App, theme: &Theme) {
    let choice = |name: &'static str, is_chosen: bool| {
        let bold = theme.ink.add_modifier(Modifier::BOLD);
        if is_chosen {
            Span::styled(format!(" ❯ {name} "), bold.patch(theme.selected))
        } else {
            Span::styled(format!("   {name} "), theme.dim)
        }
    };
    let explain = |name: &'static str, text: &'static str| {
        Line::from(vec![
            Span::styled(format!("  {name:<5}"), theme.ink),
            Span::styled(text, theme.dim),
        ])
    };
    let lines = vec![
        Line::from(vec![
            Span::styled("  AI review   ", theme.ink),
            choice("On", app.ai),
            Span::raw("  "),
            choice("Off", !app.ai),
        ]),
        Line::default(),
        explain("On", "Claude rates size and clarity, and"),
        explain("", "explains each issue. Uses your Claude usage."),
        explain("Off", "GitHub data and simple rules only."),
        explain("", "Claude is used only when you open it."),
        Line::default(),
        Line::styled("  ←/→ change  |  enter continue  |  q quit", theme.dim),
    ];
    dialog(frame, "quarry", lines, 56, theme);
}

fn render_confirm(frame: &mut Frame, question: &str, theme: &Theme) {
    const WIDTH: u16 = 58;
    let mut lines: Vec<Line> = wrap(question, usize::from(WIDTH) - 6)
        .into_iter()
        .map(|text| Line::styled(format!("  {text}"), theme.ink))
        .collect();
    lines.push(Line::default());
    lines.push(Line::styled("  y yes  |  any other key: no", theme.dim));
    dialog(frame, "sure?", lines, WIDTH, theme);
}

/// Everything about one issue in My work.
fn render_page(frame: &mut Frame, app: &App, key: &str, theme: &Theme) {
    let Some(work) = app.find_work(key) else {
        return;
    };
    let (block, [heading, _, body, hints]) = full_box(frame, "my work", theme);
    let bold = theme.ink.add_modifier(Modifier::BOLD);
    let width = usize::from(heading.width);
    let language = work.candidate.project.language_name();
    let about = format!("{key} · {language} · {}", work.stage.name());
    // What just happened wins over where you are.
    let message = app.busy.as_ref().or(app.status.as_ref());
    let message = message.map(|text| fit(text, width / 2)).unwrap_or_default();
    let about = fit(&about, width.saturating_sub(message.width() + 6));
    let line = spread(
        vec![Span::raw("  "), Span::styled(about, theme.dim)],
        vec![Span::styled(message, theme.ink), Span::raw("  ")],
        heading.width,
    );
    frame.render_widget(line, heading);

    let room = width.saturating_sub(DETAIL_INDENT + 3);
    let mut lines: Vec<Line> = wrap(&work.candidate.issue.title, width.saturating_sub(6))
        .into_iter()
        .map(|text| Line::styled(format!("   {text}"), bold))
        .collect();
    lines.push(Line::default());
    lines.extend(detail_lines(page_rows(app, work, room), theme));
    let mut selected = (0, 0);
    if !work.feedback.entries.is_empty() {
        lines.push(group_line("Conversation", theme, body.width));
    }
    for (index, entry) in work.feedback.entries.iter().enumerate() {
        let is_selected = app.entry == index + 1;
        let first = lines.len();
        lines.extend(entry_lines(app, entry, is_selected, theme, body.width));
        if is_selected {
            selected = (first, lines.len() - 1);
        }
    }
    let lines = scroll(lines, selected.0, selected.1, body.height);
    frame.render_widget(Paragraph::new(lines), body);
    let keys = if work.is_set_up() {
        "c Claude Code | t terminal | v brief | p PR | o browser | i issue | r check | esc back"
    } else if work.stage != Stage::Saved {
        "↑/↓ select | o browser | i issue | r check | d remove | esc back"
    } else {
        "enter set up | o browser | d remove | esc back"
    };
    frame.render_widget(Line::styled(keys, theme.dim).centered(), hints);
    frame.render_widget(block, frame.area().inner(Margin { horizontal: 2, vertical: 1 }));
}

/// One comment, review or failed check. The selected one is shown longer.
fn entry_lines(
    app: &App,
    entry: &Entry,
    is_selected: bool,
    theme: &Theme,
    width: u16,
) -> Vec<Line<'static>> {
    const INDENT: usize = 7;
    let most = if is_selected { 12 } else { 2 };
    let place = entry.place.as_ref().map(|place| format!(" · {place}")).unwrap_or_default();
    let mark = if entry.is_open { "to do · " } else { "" };
    let when = format!("{mark}{}", short_age(app.now - entry.at).trim());
    let room = usize::from(width).saturating_sub(when.width() + 10);
    let ink = if entry.is_open { theme.ink } else { theme.dim };
    let title = fit(&format!("{} {}{place}", entry.from, entry.what), room);
    let line = spread(
        vec![Span::styled("   › ", theme.faint), Span::styled(title, ink)],
        vec![Span::styled(when, theme.dim), Span::raw("  ")],
        width,
    );
    let mut lines = vec![if is_selected { line.style(theme.selected) } else { line }];

    let room = usize::from(width).saturating_sub(INDENT + 3);
    let mut said: Vec<String> = entry
        .body
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with("<!--"))
        .flat_map(|line| wrap(line, room))
        .take(most + 1)
        .collect();
    if said.len() > most {
        let advice = if is_selected { "…  press o to read the rest" } else { "…" };
        said[most] = String::from(advice);
    }
    lines.extend(
        said.into_iter()
            .map(|text| Line::styled(format!("{:INDENT$}{}", "", fit(&text, room)), theme.dim)),
    );
    lines
}

fn page_rows(app: &App, work: &Work, room: usize) -> Vec<(&'static str, Vec<String>)> {
    let next = match work.next_step(app.changes.get(&work.key())) {
        Step::SetUp => "Press enter to fork and clone the project.",
        Step::HandOff => "Press enter to hand it to Claude Code, or t to work in a terminal.",
        Step::Raise => "Press enter to check and open the pull request.",
        Step::Address => "Press enter to hand the open feedback to Claude Code.",
        Step::CleanUp => "Merged! Press enter to delete the local copy.",
        Step::Push => "Press enter to push your new commits to the pull request.",
        Step::Wait if work.stage == Stage::Merged => "Merged. Nothing left to do.",
        // Without a folder there is nothing to hand to Claude Code.
        Step::Wait if work.feedback.needs_work() => {
            "There is feedback to handle. Press o to open it in the browser."
        }
        Step::Wait => "Waiting for the maintainers.",
    };
    let mut rows = vec![("Next", wrap(next, room))];
    if work.is_set_up() {
        let changes = app.changes.get(&work.key());
        rows.push(("Changes", changes.map_or_else(|| vec!["looking".into()], change_lines)));
    }
    if let Some(number) = work.pull_request {
        let failed = work.feedback.entries.iter().filter(|e| e.is_open && e.what == "failed");
        let mut about = vec![format!("#{number}")];
        match failed.count() {
            0 => {}
            count => about.push(format!("{} failed", plural(count, "check"))),
        }
        if work.feedback.has_conflicts {
            about.push(String::from("conflicts with the main branch"));
        }
        rows.push(("PR", vec![about.join(" · ")]));
    }
    rows.push(("News", news_lines(app, &work.key(), room)));
    if work.is_set_up() {
        rows.push(("Folder", wrap(&work.folder.display().to_string(), room)));
        rows.push(("Branch", wrap(&work.branch, room)));
    }
    rows.push(("Link", wrap(&work.url(), room)));
    rows.into_iter()
        .map(|(label, mut texts)| {
            texts.iter_mut().for_each(|text| *text = fit(text, room));
            texts.push(String::new());
            (label, texts)
        })
        .filter(|(_, texts)| texts.len() > 1)
        .collect()
}

fn change_lines(changes: &Changes) -> Vec<String> {
    const MOST: usize = 5;
    if changes.commits.is_empty() && changes.files.is_empty() {
        return vec![String::from("none yet")];
    }
    let mut lines = vec![format!(
        "{} · {} not committed",
        plural(changes.commits.len(), "commit"),
        plural(changes.files.len(), "file")
    )];
    let items: Vec<&String> = changes.commits.iter().chain(&changes.files).collect();
    lines.extend(items.iter().take(MOST).map(|item| format!("- {item}")));
    if items.len() > MOST {
        lines.push(format!("  and {} more", items.len() - MOST));
    }
    lines
}

fn news_lines(app: &App, key: &str, room: usize) -> Vec<String> {
    const MOST: usize = 6;
    app.news
        .iter()
        .filter(|news| news.issue == key)
        .take(MOST)
        .flat_map(|news| {
            let when = age(app.now - news.found_at);
            wrap(&format!("{} ({when})", news.text), room)
        })
        .collect()
}

/// A box that covers the whole screen, with a heading and a line for hints.
fn full_box(frame: &mut Frame, title: &'static str, theme: &Theme) -> (Block<'static>, [Rect; 4]) {
    let area = frame.area().inner(Margin { horizontal: 2, vertical: 1 });
    let block = boxed(title, theme).style(theme.ground);
    let parts = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(block.inner(area));
    frame.render_widget(Clear, area);
    (block, parts)
}

fn render_reader(
    frame: &mut Frame,
    app: &App,
    key: &str,
    what: Reading,
    text: &[String],
    scroll: usize,
    theme: &Theme,
) {
    let (name, keys) = match what {
        Reading::Brief => ("brief", "↑/↓ scroll  |  space page down  |  o browser  |  esc back"),
        Reading::Handoff => {
            ("handoff", "enter open Claude Code  |  ↑/↓ scroll  |  space page down  |  esc back")
        }
        Reading::PullRequest => {
            ("pull request", "enter open it on GitHub  |  e edit  |  ↑/↓ scroll  |  esc back")
        }
    };
    let (block, [heading, _, body, hints]) = full_box(frame, name, theme);
    frame.render_widget(block, frame.area().inner(Margin { horizontal: 2, vertical: 1 }));
    let status = app.status.as_ref().map(|text| format!(" · {text}")).unwrap_or_default();
    frame.render_widget(Line::styled(format!("  {key}{status}"), theme.dim), heading);
    let lines: Vec<Line> = text
        .iter()
        .skip(scroll)
        .take(body.height.into())
        .map(|line| {
            let style = if line.starts_with('#') {
                theme.ink.add_modifier(Modifier::BOLD)
            } else {
                theme.ink
            };
            Line::styled(format!("   {line}"), style)
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), body);
    frame.render_widget(Line::styled(keys, theme.dim).centered(), hints);
}

fn render_help(frame: &mut Frame, theme: &Theme) {
    let lines: Vec<Line> = HELP
        .iter()
        .map(|(key, what)| {
            Line::from(vec![
                Span::styled(format!("  {key:<10}"), theme.ink),
                Span::styled(*what, theme.dim),
            ])
        })
        .collect();
    dialog(frame, "help", lines, 52, theme);
}

/// A box in the middle of the screen, on top of everything else.
fn dialog(
    frame: &mut Frame,
    title: &'static str,
    lines: Vec<Line<'static>>,
    width: u16,
    theme: &Theme,
) {
    let height = u16::try_from(lines.len()).unwrap_or(u16::MAX).saturating_add(3);
    let area = frame.area().centered(Constraint::Length(width), Constraint::Length(height));
    let block = boxed(title, theme).style(theme.ground);
    let [_, inner] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(block.inner(area));
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);
    frame.render_widget(Paragraph::new(lines), inner);
}

/// Puts one part at the left edge and one at the right.
fn spread(left: Vec<Span<'static>>, right: Vec<Span<'static>>, width: u16) -> Line<'static> {
    let used: usize = left.iter().chain(&right).map(|span| span.content.width()).sum();
    let mut spans = left;
    spans.push(Span::raw(" ".repeat(usize::from(width).saturating_sub(used))));
    spans.extend(right);
    Line::from(spans)
}

/// Drops lines from the top so that `first..=last` is on screen. When that
/// is taller than the screen, `first` wins.
fn scroll(
    mut lines: Vec<Line<'static>>,
    first: usize,
    last: usize,
    height: u16,
) -> Vec<Line<'static>> {
    // One line of context keeps the group heading in view.
    let hidden = (last + 1).saturating_sub(height.into()).min(first.saturating_sub(1));
    lines.drain(..hidden);
    lines
}

fn plural(count: usize, noun: &str) -> String {
    if count == 1 { format!("1 {noun}") } else { format!("{count} {noun}s") }
}

fn thousands(number: u32) -> String {
    match number {
        0..1_000 => number.to_string(),
        _ => format!("{:.1}k", f64::from(number) / 1_000.0),
    }
}

fn age(elapsed: chrono::Duration) -> String {
    match short_age(elapsed).as_str() {
        "now" => String::from("just now"),
        short => format!("{short} ago"),
    }
}

fn short_age(elapsed: chrono::Duration) -> String {
    let (minutes, hours, days) = (elapsed.num_minutes(), elapsed.num_hours(), elapsed.num_days());
    match () {
        () if minutes < 1 => String::from("now"),
        () if hours < 1 => format!("{minutes}m"),
        () if days < 1 => format!("{hours}h"),
        () if days < 60 => format!("{days}d"),
        () if days < 730 => format!("{}mo", days / 30),
        () => format!("{}y", days / 365),
    }
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::super::app::samples::{app, press};
    use super::*;

    fn draw(app: &App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| render(frame, app, &Theme::plain())).unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn the_menu() {
        let mut app = app();
        app.show_search("rust llm");
        press(&mut app, "<g>");
        insta::assert_snapshot!(draw(&app, 100, 24));
    }

    #[test]
    fn an_expanded_issue() {
        let mut app = app();
        press(&mut app, "e");
        insta::assert_snapshot!(draw(&app, 100, 24));
    }

    #[test]
    fn help() {
        let mut app = app();
        press(&mut app, "?");
        insta::assert_snapshot!(draw(&app, 100, 24));
    }

    #[test]
    fn the_startup_choice() {
        let mut app = app();
        app.mode = Mode::Startup;
        insta::assert_snapshot!(draw(&app, 100, 24));
    }

    #[test]
    fn a_reviewed_issue() {
        let mut app = app();
        app.ai = true;
        if let Some(feed) = &mut app.for_you.feed {
            let mut review = crate::ai::samples::review(crate::rank::Size::Small);
            review.ask_first = true;
            feed.candidates[1].apply_review(review);
        }
        press(&mut app, "e");
        insta::assert_snapshot!(draw(&app, 100, 24));
    }

    #[test]
    fn started_issues_and_their_brief() {
        let mut app = app();
        app.work = vec![crate::track::samples::work("acme/tool", 5)];
        app.news = vec![crate::store::SavedNews {
            issue: "acme/tool#5".into(),
            text: "ann asked for changes".into(),
            found_at: app.now,
            seen: false,
        }];
        press(&mut app, "<jjjj>e");
        insta::assert_snapshot!(draw(&app, 100, 20));
        press(&mut app, "\nv");
        insta::assert_snapshot!(draw(&app, 100, 20));
    }

    #[test]
    fn the_page_of_an_issue() {
        let mut app = app();
        app.work = vec![crate::track::samples::work("acme/tool", 5)];
        app.show_work("acme/tool#5");
        press(&mut app, "\n");
        let changes = Changes {
            commits: vec!["Return an error for an empty file".into()],
            files: vec!["src/config.rs".into(), "tests/config.rs".into()],
            unpushed: 1,
        };
        app.changes.insert("acme/tool#5".into(), changes);
        insta::assert_snapshot!(draw(&app, 100, 24));
    }

    #[test]
    fn the_page_of_a_pull_request() {
        let mut app = app();
        let mut work = crate::track::samples::work("acme/tool", 5);
        work.raised(9);
        let mut check = crate::track::samples::entry("lint", "", app.now);
        check.what = "failed".into();
        let mut old = crate::track::samples::entry("ann", "Thanks for the fix!", app.now);
        old.is_open = false;
        let review = crate::track::samples::entry("ann", &"Please add a test. ".repeat(9), app.now);
        work.feedback.entries = vec![check, review, old];
        app.work = vec![work];
        app.show_work("acme/tool#5");
        press(&mut app, "\njj");
        insta::assert_snapshot!(draw(&app, 100, 28));
        app.work[0].branch.clear();
        let without_folder = draw(&app, 100, 28);
        assert!(without_folder.contains("There is feedback to handle"));
        assert!(!without_folder.contains("set up"));
        for (width, height) in [(60, 12), (61, 13), (200, 60)] {
            draw(&app, width, height);
        }
    }

    #[test]
    fn starting_asks_first() {
        let mut app = app();
        app.workspace = "~/Projects/oss".into();
        press(&mut app, "\n");
        insta::assert_snapshot!(draw(&app, 100, 20));
    }

    #[test]
    fn small_terminals_get_a_message() {
        assert!(draw(&app(), 40, 10).contains("make the terminal bigger"));
    }

    #[test]
    fn every_size_can_be_drawn() {
        let mut app = app();
        app.work = vec![crate::track::samples::work("acme/tool", 5)];
        press(&mut app, "Ge");
        for width in 1..90 {
            for height in 1..30 {
                draw(&app, width, height);
            }
        }
        for keys in ["<jjjj>\n", "v", "\nd"] {
            press(&mut app, keys);
            for width in 1..90 {
                draw(&app, width, 12);
            }
        }
    }

    #[test]
    fn the_selected_issue_stays_on_screen() {
        let mut app = app();
        press(&mut app, "G");
        assert!(draw(&app, 100, 14).contains("Retry failed uploads"));
    }
}
