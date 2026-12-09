# Changelog

## Unreleased

- Spaces: a name, a goal and a session working in a git worktree of its own (`:Titan space`, `:Titan spaces`, `:Titan board`).
- `:Titan new` without a folder asks which, Neovim's filled in.
- The prompt keeps its height when the terminal is resized or a split opens or closes.
- A feed left in view after `:Titan close` or `:Titan end` gets its prompt back.

## 0.1.0

The first public release.

- Claude Code sessions as feeds in Neovim buffers, hosted by `titand`, kept across restarts of Neovim and `titand`.
- Permission requests, diffs and Claude's questions answered in the feed, the prompt or the inbox.
- Workers, timers and watches; earlier sessions' tools; a Chrome of each session's own.
- Shell panes in tmux or Rex; desktop notifications on macOS and Linux.
