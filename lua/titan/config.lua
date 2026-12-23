-- setup()'s options, and what they are unless you set them.

local Titand = require("titan.titand")

local M = {}

local defaults = {
  -- titand's socket; nil: titand's default.
  socket = nil,
  -- How to start titand when it isn't running; nil: don't.
  cmd = Titand.default_cmd(),
  frame_ms = 16,
  -- Notices for sessions you aren't looking at.
  notify = true,
  -- Opening a session puts its feed and prompt in the session's folder:
  -- only them on Neovim 0.13 (:bcd), the whole tab before (:tcd). "tab":
  -- the whole tab always. false: neither.
  follow_folder = true,
  -- Pictures a tool hands back (a screenshot, a PNG Claude reads), drawn in
  -- the feed this many rows tall: Neovim 0.13 in a terminal that shows
  -- pictures (kitty, Ghostty, Rex). false: only a row saying where it is.
  pictures = 12,
  -- The feed's Markdown drawn by Titan when no Markdown plugin draws it
  -- (render-markdown.nvim draws it when loaded): headings, code, bullets,
  -- quotes, rules, tables, checkboxes and callouts. "titan": Titan's even
  -- when a Markdown plugin is loaded, which then draws only your other
  -- Markdown. false: only Neovim's own highlighting.
  markdown = true,
  -- R in the feed (:Titan read): the reply, or the whole conversation, in
  -- this reader beside Neovim (tmux, Rex, kitty or WezTerm). mddog's `mdd`
  -- draws real heading sizes, tables, diagrams and math. false: none.
  reader = "mdd",
  -- The reader shows the whole conversation, since the last /clear, and
  -- keeps it whole as replies come; false: R on a reply shows that reply,
  -- and the reader follows one reply at a time. nil: whole under neorex
  -- (Rex panes) unless view = "feed", one reply elsewhere.
  reader_whole = nil,
  -- Under neorex (https://github.com/alexrlocke/neorex), Neovim's windows
  -- are Rex panes and it has one tab page: a change Claude asks to make
  -- opens in panes beside the feed instead of a tab (so do :tab Titan and
  -- :Titan share), and session lists show
  -- each row's folder and state in Rex's palette. Pictures aren't drawn
  -- under neorex, whatever this says. Only when neorex runs
  -- this Neovim (vim.g.neorex); in kitty, or Neovim alone in Rex, nothing
  -- changes. false: never.
  neorex = true,
  -- Under neorex, a session's pane shows its conversation in mddog, the
  -- prompt a Neovim pane under it. "feed": the feed, in Neovim, as
  -- everywhere else (R still opens mddog beside it).
  view = "mddog",
  -- :Titan tools downloads mddog's reader (mdd) and neorex, at the versions
  -- titan.nvim pins, into stdpath("data")/titan/tools, and says where they
  -- are; nothing else downloads them. The reader uses this mdd before one on
  -- the PATH. false: :Titan tools downloads nothing either.
  tools = true,
  -- Files dropped on the prompt are attached to the next message, not typed
  -- as paths: a picture as one Claude sees, the rest for it to read. They
  -- show above the prompt and in its bar; <M-x> removes them. false: pasted as text.
  drops = true,
  -- What :Titan and :Titan spaces add to vim.ui.select's options, to open
  -- their lists as your picker should. nil: with Snacks, your own picker
  -- layout, whole (as Snacks.picker.files opens), not its small one for
  -- choices; other pickers as they are.
  lists = nil,
  -- :Titan side opens a session's feed and prompt in a column on this side
  -- of the tab, "right" or "left" (:Titan side left|right moves it), this
  -- wide: columns, or a share of the screen when 1 or less.
  side = "right",
  side_width = 0.4,
  -- The prompt under a feed: this many rows tall when it opens. :resize
  -- still changes it.
  prompt_height = 6,
  -- Under neorex the prompt is a Rex pane, with this share of its session's
  -- place instead (0.1 to 0.9), when Rex's Autobalance Splits is off. The
  -- command line and its completion list are drawn inside that pane, so a
  -- taller one shows more of the list.
  prompt_share = 0.25,
  -- Opening a Space (:Titan spaces, :Titan space <n>) goes to a tab page of
  -- its own, in the Space's worktree, made the first time; its session, board
  -- and terminals stay there. Not under neorex, which has one tab page.
  -- false: the Space's session opens in the window you are in.
  space_tabs = true,
  -- true: <C-1>..<C-9> go to Space 1..9, <C-,> and <C-.> to the one before
  -- and after, <C-`> back to the last one, in normal, insert and terminal
  -- mode. These keys reach Neovim in Neovide, kitty and Ghostty, not in
  -- most other terminals. A config that runs :mapclear after setup() takes
  -- them away again: map them yourself then (:Titan space <n>|prev|next|last).
  space_keys = false,
  -- While a Space is in view, the window title ('titlestring') is
  -- "Space: session title"; it shows when 'title' is on. false: left alone.
  space_title = true,
  -- A note for each Space (:Titan note): a Markdown file at
  -- folder/<group>/<project folder>/<space name>.md, outside the worktree.
  -- Saving it sends what changed under "## Steer" to the Space's session,
  -- which keeps "## Plan" and "## Log" there. `groups`: { folder, name }
  -- pairs, the first holding the project names its group, else "other".
  -- Example: { folder = "~/Notes/Spaces", groups = { { "~/work", "work" } } }.
  -- false: no notes.
  space_notes = false,
  -- In Neovide, its progress bar (a thin line along the top of the window)
  -- fills while the session in view works, and runs out when the turn ends
  -- or the session waits on you. false: no bar.
  progress = true,
  -- In Rex, the session in the prompt shows on its pane and tab: a spinner
  -- while Claude works, a mark while it waits on you or has finished
  -- (rex_status.lua). false: nothing sent.
  rex_status = true,
  -- An edit Claude asks to make opens before and after in a tab of its own,
  -- where a, A and d answer it.
  auto_diff = true,
  -- How a question is put to you: (prompt, choices, done(choice)). A session
  -- asking to run a command, and whether to delete a Space. One of your own
  -- asks both everywhere; with this one, deleting asks in Rex's palette
  -- under neorex.
  ask = function(prompt, choices, done)
    vim.ui.select(choices, {
      prompt = prompt,
      format_item = function(c)
        return c.label
      end,
    }, done)
  end,
}

-- The options as they are now. `require("titan").config` is this table.
M.values = defaults

-- The `ask` above, to tell a setup's own from it.
M.default_ask = defaults.ask

-- Every option setup() takes, those that are nil unless set too
-- (:checkhealth titan names the others).
M.known = { socket = true, reader_whole = true, lists = true }
for name in pairs(defaults) do
  M.known[name] = true
end

local users = {}

-- `use(values)` now, and again each time setup() changes them.
function M.apply(use)
  users[#users + 1] = use
  use(M.values)
end

function M.setup(opts)
  M.values = vim.tbl_extend("force", M.values, opts or {})
  for _, use in ipairs(users) do
    use(M.values)
  end
end

-- Whether neorex runs this Neovim (its windows are Rex panes), and the
-- neorex settings are on.
function M.neorex()
  return M.values.neorex ~= false and vim.g.neorex == true
end

-- Whether the reader keeps the whole conversation: `reader_whole`, else
-- under neorex, where mddog shows the session (not with view = "feed":
-- the feed is there, and R reads the reply under the cursor).
function M.reader_whole()
  local w = M.values.reader_whole
  if w == nil then
    return vim.g.neorex == true and M.values.view ~= "feed"
  end
  return w == true
end

return M
