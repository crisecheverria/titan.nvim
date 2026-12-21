-- Neovide's progress bar while the session in view works: a thin bar along
-- the top of the window that fills while Claude is at it, and runs out when
-- the turn ends or the session waits on you. Only in Neovide, and nothing
-- is written in the message line: it goes through the Progress event that
-- Neovide listens to.

local Config = require("titan.config")
local List = require("titan.list")
local State = require("titan.state")

local M = {}

local ID = "titan.session"
local shown -- the key of the session the bar is for
local started -- when its turn began (uv.hrtime)
local timer -- moves the bar on while it shows

-- How full the bar is: 90% after a few minutes, never 100 while Claude
-- works. It says "working", not how far along.
local function percent()
  local secs = (vim.uv.hrtime() - started) / 1e9
  return math.floor(90 * (1 - math.exp(-secs / 60)))
end

local function send(key, pct, status)
  local s = List.by_key(key)
  pcall(vim.api.nvim_exec_autocmds, "Progress", {
    pattern = "titan",
    modeline = false,
    data = {
      id = ID,
      source = "titan",
      status = status,
      percent = pct,
      title = s and s.title or "Claude",
      message = status == "running" and "working" or "",
    },
  })
end

local function feed_of(buf)
  for _, feed in pairs(State.feeds) do
    if buf == feed.buf or buf == feed.prompt then
      return feed
    end
  end
end

-- The session in view: the one with the cursor, else the first one shown
-- in this tab page.
local function in_view()
  local feed = List.current_feed()
  if feed then
    return feed
  end
  for _, win in ipairs(vim.api.nvim_tabpage_list_wins(0)) do
    feed = feed_of(vim.api.nvim_win_get_buf(win))
    if feed then
      return feed
    end
  end
end

local function stop()
  if timer then
    timer:stop()
    timer:close()
    timer = nil
  end
end

-- Starts, moves on or ends the bar for the session in view.
function M.refresh()
  local feed = vim.g.neovide and Config.values.progress and in_view() or nil
  local busy = feed and feed.busy and feed:busy() and feed.key or nil
  if busy == shown then
    return
  end
  if shown then
    send(shown, 100, "success")
    stop()
  end
  shown = busy
  if busy then
    started = feed.turn_start or vim.uv.hrtime()
    send(busy, percent(), "running")
    timer = vim.uv.new_timer()
    timer:start(2000, 2000, vim.schedule_wrap(function()
      if shown then
        send(shown, percent(), "running")
      end
    end))
  end
end

local group = vim.api.nvim_create_augroup("titan_progress", { clear = true })
vim.api.nvim_create_autocmd({ "BufEnter", "WinEnter", "TabEnter", "TabClosed" }, {
  group = group,
  callback = function()
    M.refresh()
  end,
})
-- progress = false in a later setup() takes the bar away.
Config.apply(function()
  M.refresh()
end)

return M
