# Changelog

## Unreleased

- Spaces: a name, a goal and a session working in a git worktree of its own (`:Titan space`, `:Titan spaces`, `:Titan board`).
- `:Titan new` without a folder asks which, Neovim's filled in.
- The prompt keeps its height when the terminal is resized or a split opens or closes.
- A feed left in view after `:Titan close` or `:Titan end` gets its prompt back.
- On Neovim 0.13, opening a session moves only its feed and prompt into the session's folder (`:bcd`), not the whole tab; `follow_folder = "tab"` keeps the old way.
- On Neovim 0.13, the prompt's window is pinned: `:only` in the feed keeps it.
- On Neovim 0.13, streamed replies go into the feed as text, without splitting them into lines first.
- `:Titan build` shows which crate it compiles in a progress message (Neovim 0.12+).
- Pictures a tool hands back (a screenshot, a PNG Claude reads) show in the feed under their row, on Neovim 0.13 in a terminal that draws pictures (kitty, Ghostty, Rex); elsewhere a row says where the file is. `gf` opens one; `pictures = false` turns them off.
- Files dropped on the prompt are attached to the next message, not typed as paths: a picture as one Claude sees, the rest as paths it reads. They show above the prompt; `<M-x>` removes them (`drops = false`: pasted as text).
- `:Titan` and `:Titan spaces` open with Snacks' own picker layout, the whole of it, not its small one for choices; `lists` sets what they add to `vim.ui.select`.

## 0.1.0

The first public release.

- Claude Code sessions as feeds in Neovim buffers, hosted by `titand`, kept across restarts of Neovim and `titand`.
- Permission requests, diffs and Claude's questions answered in the feed, the prompt or the inbox.
- Workers, timers and watches; earlier sessions' tools; a Chrome of each session's own.
- Shell panes in tmux or Rex; desktop notifications on macOS and Linux.
