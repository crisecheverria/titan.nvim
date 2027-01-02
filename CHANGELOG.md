# Changelog

## Unreleased

- `:Titan antigravity [dir]` and `:Titan mistral [dir]` start a session with Google's Antigravity or Mistral's Vibe instead of Claude, with Titan's tools, its own models in `:Titan model`, and the same conversation after a restart. From Lua: `require("titan").new(dir, "mistral")`. `:checkhealth titan` says whether they are installed.
- A Space opens in a tab page of its own, made the first time with `:tcd` to its worktree; its session and board stay there, and opening it again goes back to it. This changes what opening a Space did: `space_tabs = false` keeps it in the window you are in. Not under neorex.
- Deleting a Space closes its tab page, and nothing stays in a worktree that is gone. `:restart` used to stop there with "E344: Can't find directory" and leave the tab pages after it empty.
- `require("titan").tabline_spaces()`: every Space by number with its state (⚑ needs you, … working, ✓ ready, ! error, ○ not running, ✗ worktree gone), the one in view named, for your tabline. Cached, made again when Spaces, sessions or the tab change.
- `:Titan space <n>`, `:Titan space next|prev|last` go from Space to Space (`go_space`, `next_space`, `prev_space`, `last_space` from Lua). `space_keys = true` sets `<C-1>`..`<C-9>`, `<C-,>`, `<C-.>` and `` <C-`> `` for them. `:Titan space` followed by other words now says there is no such subcommand instead of starting a new Space.
- `:Titan space new` makes a Space too, as `:Titan space` does, and completes after `:Titan space`.
- `:tab` or `:vert` before `:Titan space next|prev|last` or `:Titan board` no longer leaves an empty tab or split behind (and next and prev count from the Space in view, not from that empty tab).
- While a Space is in view, the window title is `Space: session title` (with `'title'` on); `space_title = false` turns it off.
- `:Titan` lists your Spaces first, by their number and mark in the strip and without "Space: " in front, and picking one goes to its tab page; the sessions of deleted Spaces come last, marked "Space deleted". The list is in columns, and a worktree shows as `project · branch`.
- A Space's session named after it no longer says the name twice in the window title.
- In Neovide, its progress bar fills while the session in view works and runs out when the turn ends or it waits on you; `progress = false` turns it off.
- `:Titan workflows` shows the workflow runs of the session in view, live: each run's phase and every agent's state and last step; `<CR>` on an agent shows its conversation. `/workflows` in the prompt opens it (Claude Code's own `/workflows` screen can't open in a session titand runs).
- `x` or `d` on a row of `:Titan spaces` (`<C-x>` while typing) deletes that Space, as `:Titan space delete` does, with Snacks' picker; its title says so.
- `<C-v>` in the prompt attaches a copied picture (a screenshot on the clipboard), which a terminal can't paste; with none, it does what it always does. In Neovide `<D-v>` (Cmd+V) attaches a picture too, or pastes the text.
- `:Titan side` opens a session in a column at the right of the tab (or `left`), its prompt under it, and closes it again; `:Titan side left|right` moves it. Options `side` and `side_width`.
- `:Titan commands` lists every `:Titan` command with what it does; picking one runs it. `:Titan <Tab>` completes in alphabetical order.
- Under neorex the prompt's pane is a quarter of the session's place, not 15%, so more of the command line's completion list shows; `prompt_share` sets it.
- Where Spaces share a tab page (under neorex, or `space_tabs = false`), a Space's note hides when you go to another session and comes back with its own.
- `prompt_height` sets how many rows the prompt opens with (6).
- Spaces: a name, a goal and a session working in a git worktree of its own (`:Titan space`, `:Titan spaces`, `:Titan board`).
- `:Titan new` without a folder asks which, Neovim's filled in.
- The prompt keeps its height when the terminal is resized or a split opens or closes.
- A feed left in view after `:Titan close` or `:Titan end` gets its prompt back.
- On Neovim 0.13, opening a session moves only its feed and prompt into the session's folder (`:bcd`), not the whole tab; `follow_folder = "tab"` keeps the old way.
- On Neovim 0.13, the prompt's window is pinned: `:only` in the feed keeps it.
- On Neovim 0.13, streamed replies go into the feed as text, without splitting them into lines first.
- `:Titan build` shows which crate it compiles in a progress message (Neovim 0.12+).
- Pictures a tool hands back (a screenshot, a PNG Claude reads) show in the feed under their row, on Neovim 0.13 in a terminal that draws pictures (kitty, Ghostty, Rex); elsewhere a row says where the file is. `gf` opens one; `pictures = false` turns them off.
- Files dropped on the prompt are attached to the next message, not typed as paths: a picture as one Claude sees, the rest as paths it reads. They show above the prompt and in its bar; `<M-x>` removes them (`drops = false`: pasted as text).
- `:Titan space delete` takes a Space no longer used out of the list, with its worktree if you choose.
- The feed's filetype is `titan`: only messages, replies and an open tool result are read as Markdown, each block on its own, so the feed's own rows are never drawn as a list, a quote or a code block, and a long feed parses only what is on screen. They have colours of their own (`TitanTool`, `TitanMuted`, `TitanThinking`, `TitanAsk`, `TitanError`).
- render-markdown.nvim draws the feed when it is loaded; without it, titan.nvim draws headings, code, bullets, quotes and rules itself (`markdown = false`: only Neovim's highlighting).
- `R` in the feed (`:Titan read` for the whole conversation) opens the reply in mddog's Markdown reader beside Neovim (tmux, Rex, kitty, WezTerm, Ghostty, iTerm2), with real heading sizes, tables, diagrams and math. One reader serves every session; once open it follows the session in view, each new reply and each switch, and it closes when Neovim quits. `reader = false` turns it off.
- In kitty, `R` opens the reader even when a reader pane was saved from Rex or tmux: only a pane of the terminal Neovim is in counts. kitty finds its reader again and closes it when Neovim quits, as tmux, Ghostty and iTerm2 do.
- Under neorex (Neovim whose windows are Rex panes; `neorex = false` turns this off): a session's pane shows its conversation in mddog instead of the feed, the whole of it since the last `/clear`, with the reply being written added as it comes, and kept at its end unless you scroll up; the prompt stays a Neovim pane under it, 15% of its height when Rex's Autobalance Splits is off. A change Claude asks to make opens in two panes instead of a tab, as do `:tab Titan` and `:Titan share`; session lists show each one's folder and state in Rex's palette; pictures aren't asked for or drawn.
- Under neorex, what titan.nvim itself asks is asked in Rex's palette, not in Neovim's list: `:Titan end`, `:Titan space delete`, the lists of `:Titan model`, `effort` and `mode`, and what you type for `:Titan new`, `rename` and `space`. Claude's questions, and a session asking to run a command, stay in Neovim's own list and input, even when `vim.g.neorex_config` sends `vim.ui` to Rex: the palette cuts long lines.
- `reader_whole`: the reader shows the whole conversation and keeps it whole as replies come (on by default under neorex).
- titan.nvim keeps its own mddog reader and neorex, at pinned versions built from forks of theirs. `:Titan tools` downloads and checks them and says where they are; nothing is downloaded when Neovim starts. `tools = false` uses the PATH's. The README shows a shell `nvim` that starts neorex in Rex.
- Under neorex, a question Claude asks shows in full in the session's mddog pane while `vim.ui.select` asks it.
- The whole conversation in mddog shows its pictures: those attached to a message, those a tool hands back, and picture paths typed in a message.
- `:tab Titan`, `:vert Titan` and `:split Titan` open the session picked in the new place, leaving the one in view; closing the list leaves no empty tab or window.
- `:Titan` and `:Titan spaces` open with Snacks' own picker layout, the whole of it, not its small one for choices; `lists` sets what they add to `vim.ui.select`.
- A long conversation is much lighter: while a reply arrives, tables and callouts are laid out again only where the text changed, and a long conversation is read from `titand` faster. Under neorex, Neovim no longer waits for Rex while a reply is written to mddog.
- Opening a tool's result no longer loses the place of the block after it.
- `:Titan stats` counts over the last 1,000 draws; `lag_max` and `apply_max` are still the slowest ever.
- The plugin is split into small modules in layers, described in `lua/titan/README.md`.
- `E5002: Cannot find window number` no longer shows while a Space's worktree is gone and a popup, such as a notification, is on screen.

## 0.1.0

The first public release.

- Claude Code sessions as feeds in Neovim buffers, hosted by `titand`, kept across restarts of Neovim and `titand`.
- Permission requests, diffs and Claude's questions answered in the feed, the prompt or the inbox.
- Workers, timers and watches; earlier sessions' tools; a Chrome of each session's own.
- Shell panes in tmux or Rex; desktop notifications on macOS and Linux.
