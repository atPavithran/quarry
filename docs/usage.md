# Usage

The first screen asks whether AI review is on. With it off, Claude is never used.

| Key | Does |
|---|---|
| `f` | Find issues on GitHub: `rust llm`, `fastapi`, `react size:small stars:5000 label:bug` |
| `/` | Filter the listed issues |
| `e` | Show details |
| `enter` | Start: fork, clone, make a branch and write a brief (asks first). In My work, open the issue's page |
| `n` | Add an issue to My work by its link |
| `o` | Open in the browser |
| `s` / `x` / `p` | Skip the issue / block the project / pin the project |
| `a` | Turn AI review on or off |
| `?` | Everything else |

Issues come in three lanes: **Quick wins** (small, in projects that merge quickly), **Profile** (well-known projects) and **Deep dives** (larger work). The language of a project never affects its rank.

It also works without the full-screen app: see `quarry --help`.

## My work

Issues you start land in **My work**. You can also press `n` and paste a link to any issue on GitHub, even one that is already taken. It is kept under **Not started**, and nothing is forked until you press `enter` on it.

If you already opened a pull request for an issue, quarry finds it when the pull request says it closes the issue.

### An issue's page

Press `enter` on an issue in My work. The page shows your commits, files that are not committed, news and the next step. `enter` does that next step.

| Key | Does |
|---|---|
| `c` | Shows the handoff. `enter` then opens Claude Code in the project with it |
| `t` | Opens a terminal in the project, on the issue's branch |
| `p` | Shows the pull request text. `e` edits it, and `enter` opens the pull request after you confirm. Once it is open, `p` pushes new commits |
| `v` / `b` | Read the brief / have Claude write a full one |
| `↑` `↓` | Select a comment, review or failed check |
| `o` / `i` | Open the pull request, or what is selected / the issue in the browser |
| `r` | Ask GitHub for news |

Close Claude Code or the terminal to come back to quarry.

### The handoff

The handoff tells Claude Code what the issue asks, what you did so far, and to leave pushing and pull requests to you. The project's own rules about AI help come first, when quarry finds any in its contributing files. Read them: some projects do not accept AI-written code.

It is saved in `~/.local/share/quarry/handoffs/`, outside the project, so you can also use it with another tool.

### The pull request

Claude Code writes the title and description when it finishes, as the handoff asks. Without that, quarry suggests one from your commits, using the project's own template if it has one. Edit it until you would say it yourself: it goes out under your name.

`quarry raise <link>` does the same from the command line.

### Feedback

The page of an open pull request shows every comment, review and failed check, newest first. What you still have to handle is marked **to do**, until you push a new commit or the comment is resolved.

- `enter` hands everything marked to do to Claude Code, with the lines of code it is about.
- `o` on a comment opens it in the browser, where you reply. quarry never replies for you.
- `p` pushes the new commits.

After the merge, `enter` deletes the local copy. It refuses when there are uncommitted files or commits that were never pushed. Files that git ignores, such as build output or `.env`, are deleted too. The issue stays in **My work** as a record.
