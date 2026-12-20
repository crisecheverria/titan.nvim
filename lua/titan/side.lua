-- :Titan side: a session's feed, its prompt under it, in a column at the
-- left or right edge of the tab, as chat sidebars sit beside the code. The
-- column keeps its width when windows even out; `:Titan side left` and
-- `:Titan side right` move it.

local Config = require("titan.config")
local Reader = require("titan.reader")
local Sessions = require("titan.sessions")
local State = require("titan.state")

local M = {}

-- The side it opens on when none is named: the last one used, then
-- `side` in setup().
local last = nil

-- The windows of the column in this tab.
local function windows()
  local out = {}
  for _, win in ipairs(vim.api.nvim_tabpage_list_wins(0)) do
    if vim.w[win].titan_side then
      out[#out + 1] = win
    end
  end
  return out
end

-- Its width in columns: `side_width` is columns, or a share of the screen
-- when it is 1 or less.
local function width()
  local w = Config.values.side_width or 0.4
  if w <= 1 then
    w = math.floor(vim.o.columns * w)
  end
  return math.max(20, math.min(w, vim.o.columns - 20))
end

-- The session the column shows: the one whose feed or prompt is in it.
local function shown_key()
  for _, win in ipairs(windows()) do
    local buf = vim.api.nvim_win_get_buf(win)
    local key = vim.b[buf].titan_feed or vim.b[buf].titan_prompt
    if key then
      return key
    end
  end
end

-- Which side the column is on: the window at the far left is on the left.
local function side_of(wins)
  return vim.api.nvim_win_get_position(wins[1])[2] == 0 and "left" or "right"
end

-- Marks the feed's and prompt's windows in the column made at `col` (the
-- same screen column), and holds their width.
local function settle(col)
  if not vim.api.nvim_win_is_valid(col) then
    return
  end
  local x = vim.api.nvim_win_get_position(col)[2]
  for _, win in ipairs(vim.api.nvim_tabpage_list_wins(0)) do
    local buf = vim.api.nvim_win_get_buf(win)
    if vim.api.nvim_win_get_position(win)[2] == x and (vim.b[buf].titan_feed or vim.b[buf].titan_prompt) then
      vim.w[win].titan_side = true
      vim.wo[win].winfixwidth = true
    end
  end
  vim.api.nvim_win_set_width(col, width())
end

-- Closes the column; the session goes on. Not its last window in the tab.
function M.close()
  local wins = windows()
  for i = #wins, 1, -1 do
    if #vim.api.nvim_tabpage_list_wins(0) > 1 then
      pcall(vim.api.nvim_win_close, wins[i], false)
    end
  end
end

-- Opens the column on `where` ("left" or "right") with session `key`; the
-- session in view, or the last one shown, without one; the list when there
-- is neither.
local function open(where, key)
  vim.cmd((where == "left" and "topleft" or "botright") .. " vnew")
  local col = vim.api.nvim_get_current_win()
  local empty = vim.api.nvim_get_current_buf()
  vim.bo[empty].bufhidden = "wipe"
  vim.api.nvim_win_set_width(col, width())
  key = key or (Reader.current and State.feeds[Reader.current] and Reader.current)
  local feed = key and State.feeds[key]
  if feed then
    -- Shown elsewhere in this tab: it moves to the column. Its prompt's
    -- window closes; its feed's window stays where it is, back on the file
    -- it showed before (an empty buffer when there was none).
    local tab = vim.api.nvim_get_current_tabpage()
    for _, win in ipairs(vim.fn.win_findbuf(feed.prompt)) do
      if win ~= col and vim.api.nvim_win_get_tabpage(win) == tab then
        pcall(vim.api.nvim_win_close, win, false)
      end
    end
    for _, win in ipairs(vim.fn.win_findbuf(feed.buf)) do
      if win ~= col and vim.api.nvim_win_get_tabpage(win) == tab then
        vim.api.nvim_win_call(win, function()
          local alt = vim.fn.bufnr("#")
          if alt > 0 and vim.api.nvim_buf_is_valid(alt) and alt ~= feed.buf and alt ~= feed.prompt then
            vim.cmd("buffer " .. alt)
          else
            vim.cmd("enew")
          end
        end)
      end
    end
  end
  if key then
    Sessions.open(key, nil, { here = true })
    return settle(col)
  end
  Sessions.pick(function()
    vim.schedule(function()
      -- Nothing picked: the empty column goes.
      if vim.api.nvim_win_is_valid(col) and vim.api.nvim_win_get_buf(col) == empty then
        pcall(vim.api.nvim_win_close, col, false)
      else
        settle(col)
      end
    end)
  end, { here = true })
end

-- :Titan side [left|right]. Without a side: opens the column, or closes it
-- when it is open. With one: opens it there, or moves it there.
function M.side(where)
  where = where ~= "" and where or nil
  if where and where ~= "left" and where ~= "right" then
    return vim.notify("Titan: :Titan side takes left or right", vim.log.levels.ERROR)
  end
  local wins = windows()
  if #wins > 0 then
    local now = side_of(wins)
    if not where then
      last = now
      return M.close()
    end
    if where == now then
      return vim.api.nvim_set_current_win(wins[#wins])
    end
    local key = shown_key()
    M.close()
    last = where
    return open(where, key)
  end
  where = where or last or Config.values.side or "right"
  last = where
  open(where)
end

return M
