# quarry

A fast terminal app for finding open source issues worth working on, and getting started on them.

Searching GitHub for "good first issue" mostly turns up tiny or abandoned projects, issues someone already took, and projects that rarely accept outside work. quarry starts from the other end: it finds active projects that **actually merge outside pull requests**, then looks inside them for issues **nobody has claimed**.

## Install

You need [Rust](https://rustup.rs), `git`, and the [GitHub CLI](https://cli.github.com) logged in with `gh auth login`. AI review also needs [Claude Code](https://claude.com/claude-code).

```sh
cargo install --locked --path .
quarry
```

## Use

The first screen asks whether AI review is on. With it off, Claude is never used.

| Key | Does |
|---|---|
| `f` | Find issues on GitHub: `rust llm`, `fastapi`, `react size:small stars:5000 label:bug` |
| `/` | Filter the listed issues |
| `e` | Show details |
| `enter` | Start: fork, clone, make a branch and write a brief (asks first) |
| `o` | Open in the browser |
| `s` / `x` / `p` | Skip the issue / block the project / pin the project |
| `a` | Turn AI review on or off |
| `?` | Everything else |

Issues come in three lanes: **Quick wins** (small, in projects that merge quickly), **Profile** (well-known projects) and **Deep dives** (larger work). The language of a project never affects its rank.

It also works without the full-screen app: see `quarry --help`.

## Settings

Everything in `~/.config/quarry/config.toml` is optional. These are the defaults:

```toml
topics = ["llm", "ai-agents", "mcp", "rag", "machine-learning", "developer-tools", "cli", "generative-ai"]
min_stars = 1000
pins = []                     # always check these: ["owner/name"]
blocks = []                   # never show these
workspace = "~/Projects/oss"  # where projects are cloned
review_model = "haiku"
brief_model = "sonnet"
```

## Notifications

On Linux, two timers can look for new issues once a day, and check your started issues every 30 minutes. Neither uses Claude.

```sh
cp systemd/* ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now quarry-check.timer quarry-refresh.timer
```

## What it will not do

- Comment, push or open pull requests for you.
- Run anything from a project it cloned.
- Let Claude do more than read. Issues and projects are written by strangers, so Claude gets no tools while reviewing, and can only read the cloned folder while writing a brief.

## Contribute

See [AGENTS.md](AGENTS.md) for how the code is laid out and the checks every change goes through.

## License

[MIT](LICENSE). The look follows [loom](https://github.com/wreckage0907/loom).
