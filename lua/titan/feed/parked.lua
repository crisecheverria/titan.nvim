-- Terminals opened beside a session's feed belong to that session, and a
-- Space's note to the Space's: they hide when the tab switches to another
-- session and come back with it.

local State = require("titan.state")
local View = require("titan.view")

local P = {}

-- The hidden ones: buffer, side, and size.
local parked = {}

-- The window in this tab showing a buffer marked `var` (a feed or a prompt).
function P.window_with(var)
  for _, win in ipairs(vim.api.nvim_tabpage_list_wins(0)) do
    if vim.b[vim.api.nvim_win_get_buf(win)][var] then
      return win
    end
  end
end

vim.api.nvim_create_autocmd("TermOpen", {
  group = vim.api.nvim_create_augroup("titan_terminals", { clear = true }),
  callback = function(ev)
    local win = P.window_with("titan_feed")
    if win then
      vim.b[ev.buf].titan_owner = vim.b[vim.api.nvim_win_get_buf(win)].titan_feed
    end
  end,
})

-- The session buffer `buf` belongs to: a terminal's, or for a Space's note
-- the Space's session as it is now (it can change); nil for any other.
function P.owner_of(buf)
  local id = vim.b[buf].titan_note
  if not id then
    return vim.b[buf].titan_owner
  end
  for _, sp in ipairs(State.spaces) do
    if sp.id == id and sp.agent then
      return sp.agent
    end
  end
  return "space:" .. id
end

local function park(entry)
  parked = vim.tbl_filter(function(t)
    return t.buf ~= entry.buf
  end, parked)
  table.insert(parked, entry)
end

-- Session `key`'s feed takes window `win`: another session's terminal or
-- note there is kept for later.
function P.take(win, key)
  local buf = vim.api.nvim_win_get_buf(win)
  local owner = P.owner_of(buf)
  if owner and owner ~= key then
    park({ buf = buf, vertical = true, size = math.floor(vim.o.columns / 2) })
  end
end

-- Whether `buf` is in neorex's first pane, which can't close: neorex stops
-- when it does.
local function in_first_pane(buf)
  return View.on() and View.block_of(buf) == vim.env.REX_BLOCK
end

-- Hides this tab's terminals and notes that belong to a session other than
-- `key`.
function P.hide_others(key, keep)
  for _, w in ipairs(vim.api.nvim_tabpage_list_wins(0)) do
    local buf = vim.api.nvim_win_get_buf(w)
    local owner = P.owner_of(buf)
    if owner and owner ~= key and w ~= keep and #vim.api.nvim_tabpage_list_wins(0) > 1 and not in_first_pane(buf) then
      local vertical = vim.api.nvim_win_get_width(w) < vim.o.columns
      park({
        buf = buf,
        vertical = vertical,
        size = vertical and vim.api.nvim_win_get_width(w) or vim.api.nvim_win_get_height(w),
      })
      vim.api.nvim_win_hide(w)
    end
  end
end

local function at_edge(t)
  vim.cmd(("botright %s%dsplit"):format(t.vertical and "vertical " or "", t.size))
  vim.api.nvim_win_set_buf(0, t.buf)
end

-- `key`'s hidden ones that are still there and not on screen, which are
-- hidden no more.
local function unpark(key)
  local function mine(t)
    return vim.api.nvim_buf_is_valid(t.buf) and P.owner_of(t.buf) == key
  end
  local out = vim.tbl_filter(mine, parked)
  parked = vim.tbl_filter(function(t)
    return vim.api.nvim_buf_is_valid(t.buf) and not mine(t)
  end, parked)
  return vim.tbl_filter(function(t)
    return #vim.fn.win_findbuf(t.buf) == 0
  end, out)
end

-- Brings back what hide_others hid of `key`'s, where it was, or as
-- `show(entry)` does; window `back` is the current one after.
function P.bring_back(key, back, show)
  vim.iter(unpark(key)):each(show or at_edge)
  vim.api.nvim_set_current_win(back)
end

return P
