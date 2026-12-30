# Changelog

Changes a user would notice, newest first.

## Unreleased

- `quarry repo owner/name` lists a project's unclaimed issues, best first.
- `quarry find rust llm` finds issues by language, framework or topic.
- `quarry refresh` collects suggestions from AI projects and developer tools; `quarry list` shows them.
- Settings live in `~/.config/quarry/config.toml`: topics, minimum stars, pins and blocks.
- Running `quarry` opens a full-screen app to browse, filter, search, skip, pin and block.
- AI review is a choice made on the first screen. When it is off, Claude is never used.
- Press enter on an issue (or run `quarry start owner/name#42`) to fork, clone, branch and get a brief.
- Started issues are followed: replies, reviews, failed checks, merges and competing pull requests, each notified once. `quarry check` and the timers in `systemd/` do it in the background.
- Press `n` (or run `quarry add <link>`) to keep any GitHub issue in My work, and set it up later.
- An issue in My work has its own page, with your commits, news and the next step. From there, `c` hands it to Claude Code and `t` opens a terminal.
- `p` on the page of an issue shows the pull request, lets you edit it, and opens it after you confirm. Later it pushes new commits.
- The page of an issue shows comments, reviews and failed checks. Hand what is open to Claude Code, or press `o` to reply in the browser. After a merge, it can delete the local copy.
