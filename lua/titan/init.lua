-- Titan in Neovim: titand's sessions, their feeds, and what needs you.
--
--   :Titan               the session list (needs you first, then news)
--   :Titan new [dir]     a new session in dir; without one, asks which folder
--   :Titan antigravity [dir], :Titan mistral [dir]  the same with another agent than Claude
--   :Titan next          the next session that needs you or has news
--   :Titan end           end the session in view
--   :Titan model [m]     the model of the session in view (fable, opus, sonnet, haiku; another agent's own)
--   :Titan effort [e]    its effort (low, medium, high, xhigh, max)
--   :Titan mode [m]      its permission mode (manual, acceptEdits, auto, bypassPermissions)
--   :Titan export        the conversation in view as Markdown, in a buffer to :w
--   :Titan copy          the same, to the clipboard
--   :Titan share         a cleaned copy to give someone (secrets, emails, home hidden)
--   :Titan continue file a new session carrying on from a shared copy
--   :Titan inbox         everything that needs you, answered in place
--   :Titan workflows     the workflow runs of the session in view, live (/workflows in its prompt too)
--   :Titan close         close the feed in view (the session goes on)
--   :tab Titan, :vert Titan ...   open the session in a new tab or split
--   :Titan side [left|right]  the session in a column at the side; again closes it
--   :Titan stats         how late the feed in view draws
--   :Titan spaces        the Spaces: open one's session, or its board
--   :Titan space [new]   a new Space: name, goal, project folder
--   :Titan space delete  a Space no longer used, out of the list
--   :Titan space <n>     go to Space n (its own tab page, in its worktree)
--   :Titan space next|prev|last  the next Space, the one before, the last one you were in
--   :Titan board         where the work stands in the Space in view
--   :Titan browse [url]  opens url (or the one under the cursor) in your browser
--   :Titan tools         mddog's reader and neorex, pinned: installs them, says where
--   :Titan restart       ends titand and starts the build on disk; sessions keep running
--
-- require("titan").statusline() gives "⚑ 2 · ● 1 · … 3" (need you · have
-- news · working); require("titan").counts() gives the three numbers.
-- require("titan").tabline_spaces() gives the Spaces strip, for a tabline.
-- titand is started when nothing answers on its socket.
--
-- This file is what others call: each function below and the module it
-- lives in, loaded when it is first called. README.md beside it says what
-- each module is for.

local Client = require("titan.client")
local Config = require("titan.config")
-- Listens from the start: a session may ask before anything is opened.
require("titan.notices")
-- So does the Spaces strip: it follows the tab in view.
require("titan.strip")
-- And a Space's tab page, for a Space picked in :Titan's list.
require("titan.tabs")
-- And what a deleted Space leaves: its tab page, a folder that is gone.
require("titan.tidy")

-- The options, read and changed as `require("titan").config`.
local M = setmetatable({}, {
  __index = function(_, name)
    return name == "config" and Config.values or nil
  end,
  __newindex = function(t, name, value)
    if name == "config" then
      Config.values = value
    else
      rawset(t, name, value)
    end
  end,
})

-- The function `name` of titan.`module`.
local function from(module, name)
  return function(...)
    return require("titan." .. module)[name](...)
  end
end

-- Sessions.
M.open = from("sessions", "open")
M.new = from("sessions", "new")
M.pick = from("sessions", "pick")
M.next = from("sessions", "next")
M.close = from("sessions", "close")
M.end_session = from("sessions", "end_session")
M.set = from("sessions", "set")
M.rename = from("sessions", "rename")
M.stats = from("sessions", "stats")
M.follow_open = from("sessions", "follow_open")
M.side = from("side", "side")
M.counts = from("list", "counts")
M.statusline = from("list", "statusline")

-- The conversation in view.
M.read = from("share", "read")
M.export = from("share", "export")
M.continue_shared = from("share", "continue_shared")

-- The inbox, workers, workflows and MCP servers.
M.inbox = from("inbox", "open")
M.inbox_refresh = from("inbox", "refresh")
M.workers = from("workers", "open")
M.workers_draw = from("workers", "draw")
M.workflows = from("workflows", "open")
M.workflows_refresh = from("workflows", "refresh")
M.mcp = from("mcp", "open")
M.mcp_draw = from("mcp", "draw")
M.mcp_refresh = from("mcp", "refresh")

-- Spaces.
M.spaces = from("spaces", "spaces")
M.new_space = from("spaces", "new_space")
M.open_space = from("spaces", "open_space")
M.delete_space = from("spaces", "delete_space")
M.board = from("spaces", "board")
M.note = from("notes", "open")
M.tabline_spaces = from("strip", "tabline")
M.go_space = from("tabs", "go")
M.next_space = from("tabs", "next")
M.prev_space = from("tabs", "prev")
M.last_space = from("tabs", "last")

-- titand, and the programs beside Neovim.
M.connect = Client.connect
M.restart = Client.restart
M.build = from("build", "build")
M.tools = from("tools", "run")
M.neorex = Config.neorex

function M.revive()
  require("titan.revive")()
end

-- For tests and scripts.
function M._state()
  return Client
end
M._reader_whole = Config.reader_whole

function M.setup(opts)
  Config.setup(opts)
  require("titan.command")()
  vim.api.nvim_create_autocmd({ "SessionLoadPost", "VimEnter" }, {
    group = vim.api.nvim_create_augroup("titan_revive", { clear = true }),
    callback = function()
      vim.schedule(M.revive)
    end,
  })
  local group = vim.api.nvim_create_augroup("titan_focus", { clear = true })
  for event, focused in pairs({ FocusGained = true, FocusLost = false }) do
    vim.api.nvim_create_autocmd(event, {
      group = group,
      callback = function()
        Client.tell_focus(focused)
      end,
    })
  end
  Client.connect()
end

return M
