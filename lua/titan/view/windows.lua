-- Neovim's windows beside a session's mddog pane: one split from its small
-- prompt goes beside mddog, and a file opened in the prompt's window gets a
-- window of its own.

local State = require("titan.state")
local V = require("titan.view.base")

local group = vim.api.nvim_create_augroup("titan_view_windows", { clear = true })

-- The layout node directly holding `win`: 'row' or 'col', or nil.
local function parent_of(win)
  local function find(node)
    if node[1] == "leaf" then
      return
    end
    for _, c in ipairs(node[2]) do
      if c[1] == "leaf" and c[2] == win then
        return node[1]
      end
      local p = find(c)
      if p then
        return p
      end
    end
  end
  return find(vim.fn.winlayout(vim.api.nvim_tabpage_get_number(vim.api.nvim_win_get_tabpage(win))))
end

-- A window split from a session's prompt (:vsplit, <C-w>v, :split) would
-- cut the prompt's small pane in two: its Rex pane is moved beside the
-- session's mddog pane instead, the height of it, as Neovim's splitright
-- and splitbelow say. Not the feed's own window.
function V.split_from(from, win)
  local key = vim.b[vim.api.nvim_win_get_buf(from)].titan_prompt
  local mdd = key and V.panes[key]
  if not mdd or vim.api.nvim_win_get_config(win).relative ~= "" then
    return
  end
  local dir
  if parent_of(win) == "col" then
    dir = vim.o.splitbelow and "below" or "above"
  else
    dir = vim.o.splitright and "right" or "left"
  end
  local before = {}
  for _, b in ipairs(V.blocks() or {}) do
    before[b.block_id] = true
  end
  -- neorex makes the window's pane a moment after: looked for a few times.
  local tries = 0
  local function move()
    tries = tries + 1
    if not vim.api.nvim_win_is_valid(win) or V.panes[key] ~= mdd then
      return
    end
    -- The feed's own window, made from the prompt when it comes back.
    -- (:vsplit's window shows the prompt too, until a file is opened.)
    if vim.b[vim.api.nvim_win_get_buf(win)].titan_feed then
      return
    end
    for _, b in ipairs(V.blocks() or {}) do
      if not before[b.block_id] and b.block_id ~= mdd then
        -- Narrower, mddog wraps its lines again and its end moves down:
        -- kept in view when it showed it.
        local follow = V.at_end(mdd)
        V.run({ V.rex(), "move", b.block_id, dir, mdd })
        -- Rex keeps its focus where it was (the mddog pane beside), and
        -- keys typed in the moved window (:Titan inbox's a, A) would go
        -- there: the window Neovim is in gets it back.
        if win == vim.api.nvim_get_current_win() then
          V.run({ V.rex(), "focus", b.block_id })
        end
        if follow then
          vim.defer_fn(function()
            if V.panes[key] == mdd then
              V.to_end(key)
            end
          end, 300)
        end
        return
      end
    end
    if tries < 20 then
      vim.defer_fn(move, 50)
    end
  end
  vim.defer_fn(move, 50)
end

local function is_float(win)
  return vim.api.nvim_win_get_config(win).relative ~= ""
end

-- The last window entered that isn't a float: where a picker (a float
-- over it) was opened from.
local last_tiled

vim.api.nvim_create_autocmd("WinEnter", {
  group = group,
  callback = function()
    local win = vim.api.nvim_get_current_win()
    if not is_float(win) then
      last_tiled = win
    end
  end,
})

vim.api.nvim_create_autocmd("WinNew", {
  group = group,
  callback = function()
    if not vim.g.neorex or next(V.panes) == nil then
      return
    end
    local win = vim.api.nvim_get_current_win()
    local from = vim.fn.win_getid(vim.fn.winnr("#"))
    -- Made from a picker's float (snacks opens a file in a split of its
    -- own): from the window under it.
    if from == 0 or not vim.api.nvim_win_is_valid(from) or is_float(from) then
      from = last_tiled
    end
    if from and from ~= win and vim.api.nvim_win_is_valid(from) then
      pcall(V.split_from, from, win)
    end
  end,
})

-- Buffer `buf` in a window split from prompt window `pwin`, which goes
-- beside the mddog pane (V.split_from) and is the current one after.
function V.beside(pwin, buf)
  vim.api.nvim_set_current_win(pwin)
  vim.cmd("vsplit")
  local win = vim.api.nvim_get_current_win()
  -- A split takes its window's settings: the prompt's bar, no numbers
  -- and its fixed height aren't the file's.
  for _, o in ipairs({ "winbar", "number", "relativenumber", "signcolumn", "winfixheight", "winhighlight" }) do
    vim.wo[win][o] = vim.api.nvim_get_option_value(o, { scope = "global" })
  end
  vim.api.nvim_win_set_buf(win, buf)
  return win
end

-- The session whose prompt was in window `win` and isn't shown any more:
-- the buffer that took its place pushed it out.
local function pushed_out(win)
  if not vim.w[win].titan_prompt_set then
    return
  end
  for key, feed in pairs(State.feeds) do
    if V.panes[key] and vim.api.nvim_buf_is_valid(feed.prompt) and #vim.fn.win_findbuf(feed.prompt) == 0 then
      return feed
    end
  end
end

-- A file opened in a session's prompt window (a picker, :e, gf) doesn't
-- take the prompt's place: the prompt comes back, and the file opens in a
-- window of its own, which goes beside the mddog pane (V.split_from).
vim.api.nvim_create_autocmd("BufWinEnter", {
  group = group,
  callback = function(ev)
    if not vim.g.neorex or next(V.panes) == nil then
      return
    end
    local b = vim.b[ev.buf]
    if b.titan_prompt or b.titan_feed then
      return
    end
    local win = vim.api.nvim_get_current_win()
    if vim.api.nvim_win_get_buf(win) ~= ev.buf or not pushed_out(win) then
      return
    end
    -- After the picker or command is done, with the cursor where it went.
    vim.schedule(function()
      local feed = vim.api.nvim_win_is_valid(win) and vim.api.nvim_win_get_buf(win) == ev.buf and pushed_out(win)
      if not feed then
        return
      end
      local cursor = vim.api.nvim_win_get_cursor(win)
      vim.api.nvim_win_set_buf(win, feed.prompt)
      local file = V.beside(win, ev.buf)
      pcall(vim.api.nvim_win_set_cursor, file, cursor)
    end)
  end,
})

return V
