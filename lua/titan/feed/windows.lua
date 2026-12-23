-- A feed's windows: the feed, its prompt under it, and the focus between
-- them.

local Config = require("titan.config")
local Markdown = require("titan.markdown")
local Parked = require("titan.feed.parked")
local Reader = require("titan.reader")
local View = require("titan.view")
local F = require("titan.feed.base")

-- Closes this feed's windows and stops following it; the session goes on.
function F:close()
  for _, b in ipairs({ self.prompt, self.buf }) do
    if vim.api.nvim_buf_is_valid(b) then
      pcall(vim.api.nvim_buf_delete, b, { force = true })
    end
  end
end

function F:focus_prompt()
  for _, win in ipairs(vim.fn.win_findbuf(self.prompt)) do
    vim.api.nvim_set_current_win(win)
    vim.cmd("startinsert!")
    if vim.g.neorex then
      self:keep_prompt_focus(win)
    end
    return
  end
  -- Its prompt's window is gone (closed by hand, or the feed came back in a
  -- window on its own): show the feed again, which makes one.
  if vim.api.nvim_buf_is_valid(self.prompt) and vim.api.nvim_buf_is_valid(self.buf) then
    self:show()
  end
end

-- Under neorex, Rex gives focus back to the pane a palette was opened
-- from once it closes, after the prompt was focused: the feed's pane, when
-- :Titan was run there. A move to this feed within a second of focusing
-- the prompt goes back to it.
function F:keep_prompt_focus(win)
  local deadline = vim.uv.now() + 1000
  vim.api.nvim_create_autocmd("WinEnter", {
    group = vim.api.nvim_create_augroup("titan_keep_prompt", { clear = true }),
    callback = function()
      if vim.uv.now() > deadline or not vim.api.nvim_win_is_valid(win) then
        return true
      end
      if vim.api.nvim_get_current_buf() == self.buf then
        vim.schedule(function()
          if vim.api.nvim_win_is_valid(win) then
            vim.api.nvim_set_current_win(win)
            vim.cmd("startinsert!")
          end
        end)
        return true
      end
    end,
  })
end

-- The prompt's window: this many lines (`prompt_height`).
local function prompt_height()
  return math.max(1, tonumber(Config.values.prompt_height) or 6)
end

-- The prompt's height stays when Neovim evens out windows: a terminal
-- resized, a split opened or closed. :resize still changes it. Only this
-- window's: windows opened later don't take it on. On Neovim 0.13 it is
-- pinned too: :only keeps it; only closing it by name closes it.
local function fix_height(win)
  vim.api.nvim_set_option_value("winfixheight", true, { scope = "local", win = win })
  if vim.fn.exists("+winpinned") == 1 then
    vim.api.nvim_set_option_value("winpinned", true, { scope = "local", win = win })
  end
end

local function shows(win, var)
  return vim.b[vim.api.nvim_win_get_buf(win)][var] ~= nil
end

-- The window a feed takes in this tab: the feed's already there, else the
-- current one. Run from a prompt, a note or a terminal with no feed window
-- (under neorex the feed's place is a mddog pane), a new one above the
-- prompt, which keeps its own.
local function feed_place()
  local here = vim.api.nvim_get_current_win()
  if shows(here, "titan_feed") then
    return here
  end
  local win = Parked.window_with("titan_feed")
  if win then
    return win
  end
  local beside = shows(here, "titan_prompt") or Parked.owner_of(vim.api.nvim_win_get_buf(here))
  local prompt = beside and Parked.window_with("titan_prompt")
  if not prompt then
    return here
  end
  vim.api.nvim_set_current_win(shows(here, "titan_prompt") and here or prompt)
  vim.cmd("aboveleft split")
  return vim.api.nvim_get_current_win()
end

-- Shows the feed with its prompt under it. Switching sessions reuses the
-- feed and prompt windows already in this tab; else the feed takes the
-- current window. `opts.here`: the current window, a place made for it
-- (:tab Titan under neorex, :vert Titan), with a prompt of its own, and
-- the sessions already in view left as they are.
function F:show(opts)
  local alone = opts and opts.here
  local win = alone and vim.api.nvim_get_current_win() or feed_place()
  Parked.take(win, self.key)
  if not alone then
    Parked.hide_others(self.key, win)
  end
  vim.api.nvim_set_current_win(win)
  vim.api.nvim_win_set_buf(win, self.buf)
  -- Another session in view: the reader shows its latest reply.
  if Reader.current ~= self.key then
    Reader.current = self.key
    Reader.follow(self.key, self.last_reply)
  end
  vim.wo[win].wrap = true
  vim.wo[win].linebreak = true
  vim.wo[win].conceallevel = 2
  -- Titan's style keeps Markdown drawn on the cursor's row too; a plugin
  -- that draws the feed decides that itself.
  vim.wo[win].concealcursor = Markdown.plugin_draws(self.buf) and "" or "nc"
  vim.wo[win].number = false
  vim.wo[win].relativenumber = false
  vim.wo[win].signcolumn = "no"
  -- The feed takes what room there is (its window may have held a prompt).
  vim.api.nvim_set_option_value("winfixheight", false, { scope = "local", win = win })
  vim.api.nvim_win_set_cursor(win, { vim.api.nvim_buf_line_count(self.buf), 0 })
  local pwin = not alone and Parked.window_with("titan_prompt") or nil
  if pwin and pwin ~= win then
    vim.api.nvim_win_set_buf(pwin, self.prompt)
    fix_height(pwin)
  else
    vim.cmd("belowright " .. prompt_height() .. "split")
    pwin = vim.api.nvim_get_current_win()
    vim.api.nvim_win_set_buf(pwin, self.prompt)
    fix_height(pwin)
    vim.api.nvim_set_current_win(win)
  end
  -- A prompt window this Neovim hasn't set up (a new one, or one :restart
  -- or a session file brought back at whatever size): its height and
  -- looks. One set up before keeps the height it was given.
  if not vim.w[pwin].titan_prompt_set then
    vim.w[pwin].titan_prompt_set = true
    vim.api.nvim_win_set_height(pwin, prompt_height())
    vim.wo[pwin].winbar = F.PROMPT_BAR
    vim.wo[pwin].number = false
    vim.wo[pwin].relativenumber = false
    vim.wo[pwin].signcolumn = "no"
  end
  if not View.on() then
    Parked.bring_back(self.key, win)
  end
  self:winbar()
  self:load_completions()
  self:request({ op = "seen" })
  self:focus_prompt()
  -- Under neorex: its conversation in mddog, in the feed's place.
  View.attach(self, function()
    self:bring_back_beside()
  end)
end

-- Under neorex, once the session's mddog pane is there: its terminals and
-- note come back beside that pane, as when they were split from the prompt.
function F:bring_back_beside()
  local pwin = vim.api.nvim_buf_is_valid(self.prompt) and vim.fn.win_findbuf(self.prompt)[1]
  if not pwin then
    return
  end
  Parked.bring_back(self.key, vim.api.nvim_get_current_win(), function(t)
    View.beside(pwin, t.buf)
  end)
end

return F
