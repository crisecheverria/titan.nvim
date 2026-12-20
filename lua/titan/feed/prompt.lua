-- The prompt: files dropped on it, sending what it holds, and completing
-- @files and /commands in it.

local Config = require("titan.config")
local Drop = require("titan.drop")
local State = require("titan.state")
local F = require("titan.feed.base")

local attach_ns = vim.api.nvim_create_namespace("titan_attach")

-- Files dropped on a prompt are attached, not typed: a terminal pastes a
-- drop as paths (drop.lua). F.drops = false: pasted as text.
Config.apply(function(config)
  F.drops = config.drops ~= false
end)
local paste = vim.paste
vim.paste = function(lines, phase)
  local feed = State.feeds[vim.b.titan_prompt or ""]
  if feed and F.drops and phase == -1 then
    local paths = Drop.paths(table.concat(lines, "\n"))
    if paths then
      feed:attach(paths)
      return true
    end
  end
  return paste(lines, phase)
end

-- Files for the next message: `paths` added to them, or nil to clear them.
-- They show above the prompt, by name.
function F:attach(paths)
  if paths == nil then
    self.attached = nil
  else
    self.attached = self.attached or {}
    for _, path in ipairs(paths) do
      if not vim.tbl_contains(self.attached, path) then
        self.attached[#self.attached + 1] = path
      end
    end
  end
  if not vim.api.nvim_buf_is_valid(self.prompt) then
    return
  end
  vim.api.nvim_buf_clear_namespace(self.prompt, attach_ns, 0, -1)
  if self.attached and #self.attached > 0 then
    local names = vim.tbl_map(function(path) return vim.fn.fnamemodify(path, ":t") end, self.attached)
    vim.api.nvim_buf_set_extmark(self.prompt, attach_ns, 0, 0, {
      virt_lines = { { { "📎 " .. table.concat(names, " · ") .. "   <M-x> removes them", "Comment" } } },
      virt_lines_above = true,
    })
    -- The line above the first shows only with the window at its top.
    for _, win in ipairs(vim.fn.win_findbuf(self.prompt)) do
      vim.api.nvim_win_call(win, function()
        vim.fn.winrestview({ topline = 1, topfill = 1 })
      end)
    end
  end
  self:winbar()
end

-- Sends the prompt's text and its files; with `queue`, after this turn.
function F:send(queue)
  local text = table.concat(vim.api.nvim_buf_get_lines(self.prompt, 0, -1, false), "\n")
  local files = self.attached or {}
  if not text:match("%S") and #files == 0 then
    return
  end
  -- Claude reads nothing new while it waits on a question or a
  -- permission: go to it instead, and keep the message for after.
  local waiting, row = self:pending()
  if waiting then
    return self:to_pending(waiting, row)
  end
  -- /workflows is a screen of Claude Code's own terminal, which a session
  -- here can't open: :Titan workflows shows the same, in its place.
  if text:match("^%s*/workflows%s*$") and #files == 0 then
    vim.api.nvim_buf_set_lines(self.prompt, 0, -1, false, {})
    return vim.cmd("Titan workflows")
  end
  vim.api.nvim_buf_set_lines(self.prompt, 0, -1, false, {})
  self:request({ op = queue and "queue" or "send", text = text, attachments = #files > 0 and files or nil })
  self:attach(nil)
  self.sent_at = vim.uv.hrtime()
  self:winbar()
end

-- Loads what the prompt completes, once per session shown.
function F:load_completions()
  self.client:request({ op = "files", session = self.key }, function(m)
    self.files = m.files or {}
  end)
  self.client:request({ op = "commands", session = self.key }, function(m)
    self.commands = m.commands or {}
  end)
end

-- 'omnifunc' of every prompt: @ mentions and slash commands.
function F.omnifunc(findstart, base)
  local key = vim.b.titan_prompt
  local feed = key and State.feeds[key]
  if findstart == 1 then
    local line = vim.api.nvim_get_current_line():sub(1, vim.api.nvim_win_get_cursor(0)[2])
    local at = line:find("@[^%s]*$")
    if at then
      return at - 1
    end
    if vim.api.nvim_win_get_cursor(0)[1] == 1 and line:match("^/%S*$") then
      return 0
    end
    return -3
  end
  if not feed then
    return {}
  end
  if base:sub(1, 1) == "@" then
    local q = base:sub(2)
    local files = feed.files or {}
    if q == "" then
      return vim.list_slice(files, 1, 200)
    end
    return vim.fn.matchfuzzy(files, q, { limit = 200 })
  end
  local out = {}
  for _, c in ipairs(feed.commands or {}) do
    local word = "/" .. c.name
    if word:find(base, 1, true) == 1 then
      out[#out + 1] = { word = word, menu = c.description, info = c.hint }
    end
  end
  return out
end

return F
