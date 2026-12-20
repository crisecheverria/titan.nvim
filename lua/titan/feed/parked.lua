-- Terminals opened beside a session's feed belong to that session: they
-- hide when the tab switches to another session and come back with it.

local P = {}

-- key -> the hidden ones: buffer, side, and size.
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

local function park(owner, terminal)
  parked[owner] = parked[owner] or {}
  table.insert(parked[owner], terminal)
end

-- Session `key`'s feed takes window `win`: another session's terminal there
-- is kept for later.
function P.take(win, key)
  local buf = vim.api.nvim_win_get_buf(win)
  local owner = vim.b[buf].titan_owner
  if owner and owner ~= key then
    park(owner, { buf = buf, vertical = true, size = math.floor(vim.o.columns / 2) })
  end
end

-- Hides this tab's terminals that belong to a session other than `key`.
function P.hide_others(key, keep)
  for _, w in ipairs(vim.api.nvim_tabpage_list_wins(0)) do
    local buf = vim.api.nvim_win_get_buf(w)
    local owner = vim.b[buf].titan_owner
    if owner and owner ~= key and w ~= keep and #vim.api.nvim_tabpage_list_wins(0) > 1 then
      local vertical = vim.api.nvim_win_get_width(w) < vim.o.columns
      park(owner, {
        buf = buf,
        vertical = vertical,
        size = vertical and vim.api.nvim_win_get_width(w) or vim.api.nvim_win_get_height(w),
      })
      vim.api.nvim_win_hide(w)
    end
  end
end

-- Brings back `key`'s terminals hidden by hide_others, where they were.
function P.bring_back(key, back)
  for _, t in ipairs(parked[key] or {}) do
    if vim.api.nvim_buf_is_valid(t.buf) and #vim.fn.win_findbuf(t.buf) == 0 then
      vim.cmd(("botright %s%dsplit"):format(t.vertical and "vertical " or "", t.size))
      vim.api.nvim_win_set_buf(0, t.buf)
    end
  end
  parked[key] = nil
  vim.api.nvim_set_current_win(back)
end

return P
