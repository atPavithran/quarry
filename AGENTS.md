# Working on quarry

A Rust terminal app that finds open source issues worth working on. Keep it easy to read: its owner is learning Rust from it.

## Where things are

Read them in this order:

| File | Does |
|---|---|
| `src/issues.rs` | What an issue and a project are |
| `src/rank.rs` | Decides what is claimed, how big it is, its lane and its score |
| `src/search.rs` | Turns `rust llm size:small` into a GitHub search |
| `src/github.rs` | Every request to GitHub, through `gh` |
| `src/discover.rs` | Reads many projects in parallel |
| `src/store.rs`, `src/config.rs` | What is remembered, and your settings |
| `src/ai.rs` | Every request to Claude, and the on/off switch |
| `src/workspace.rs` | Fork, clone, branch and the basic brief |
| `src/handoff.rs` | Writes what Claude Code is told about an issue |
| `src/pull.rs` | The pull request text, before it is sent |
| `src/track.rs`, `src/nudge.rs` | Follows started issues; notifies |
| `src/tui/app.rs` | What the app shows and how keys change it |
| `src/tui/ui.rs`, `src/tui/text.rs` | Draws it |
| `src/tui/mod.rs` | The event loop and background work |

`issues`, `rank`, `search`, `track`, `handoff`, `pull` and `tui/app` are plain logic without I/O, so they are tested with plain values. `scripts/hygiene.sh` keeps them that way.

## Set up a clone

```sh
uv tool install pre-commit
pre-commit install
```

## Making a change

1. Open an issue that says what and why.
2. Branch from an up-to-date `main`: `feat/12-short-name`.
3. Commit in small steps: `feat(search): find issues by language`.
4. Run `scripts/verify.sh`.
5. Push and open a PR that closes the issue.
6. When CI is green, the owner reviews and merges it on GitHub (squash).

Commit types: `feat fix docs style refactor perf test build ci chore revert release`. The scope is optional.

## Which check catches what

| Check | Catches | Runs |
|---|---|---|
| `cargo fmt` | Inconsistent formatting | Commit, CI |
| `cargo clippy` | Likely bugs, unidiomatic code, code that can crash | Commit, CI |
| `scripts/hygiene.sh` | Leftover task notes, dead code, I/O in pure logic | Commit, CI |
| `scripts/commit-msg.sh` | Badly formed commit messages and PR titles | Commit, CI |
| `cargo test` | Wrong behaviour | Push, CI |
| Release build and smoke test | A binary that does not build or start | CI |
| Kani proof | A project name that could escape the workspace folder | CI |
| Weekly job | macOS breakage, dependencies with known security holes | Mondays |

## Rules

- No `unsafe`, `unwrap`, `expect`, `panic!` or `todo!` in the app. Return a `Result` instead. Tests may use `unwrap`, `expect` and `panic!`.
- Tests never call GitHub or Claude, and never read the real home folder.
- Nothing merges to `main` without a PR.
